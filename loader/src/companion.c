/*
 * Moji FontLoader — Root companion handler (pure C11, zero C++ runtime).
 *
 * Reads /data/adb/font_engine/watchdog.tripped, loader.conf (per-app filter),
 * preload.list (from FontEngine), and scans enabled modules under
 * /data/adb/modules/ (plus KernelSU meta-overlayfs mnt) for font overlays
 * across /system/fonts and /product/fonts.
 */

#include "companion_logic.h"
#include "protocol.h"
#include "zygisk.h"

#include <android/log.h>
#include <dirent.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>

#define LOG_TAG "MojiFL"
#define LOGI(...) __android_log_print(ANDROID_LOG_INFO, LOG_TAG, __VA_ARGS__)

#define STATE_DIR "/data/adb/font_engine"
#define WATCHDOG_TRIPPED_PATH STATE_DIR "/watchdog.tripped"
#define LOADER_CONF_PATH STATE_DIR "/loader.conf"
#define PRELOAD_LIST_PATH STATE_DIR "/preload.list"
#define MODULES_DIR "/data/adb/modules"
#define FONT_ENGINE_MOD_DIR MODULES_DIR "/font_engine"
#define METAMODULE_MNT_DIR "/data/adb/metamodule/mnt"

struct file_stamp {
    bool exists;
    time_t sec;
    long nsec;
    off_t size;
    ino_t ino;
};

struct font_cache {
    size_t count;
    char paths[MOJI_MAX_FONTS][MOJI_MAX_PATH_LEN];
    struct file_stamp manifest_stamp;
    uint64_t modules_fingerprint;
    bool loaded;
};

static pthread_mutex_t g_lock = PTHREAD_MUTEX_INITIALIZER;
/* Zero-initialized so large buffers live in .bss (0 bytes on disk); initialized on first refresh. */
static struct moji_loader_config g_cfg;
static struct file_stamp g_cfg_stamp;
static bool g_cfg_loaded = false;
static struct font_cache g_fonts;

static struct file_stamp stat_stamp(const char *path) {
    struct file_stamp fs = { .exists = false, .sec = 0, .nsec = 0, .size = 0, .ino = 0 };
    struct stat st;
    if (stat(path, &st) == 0) {
        fs.exists = true;
        fs.sec = st.st_mtim.tv_sec;
        fs.nsec = st.st_mtim.tv_nsec;
        fs.size = st.st_size;
        fs.ino = st.st_ino;
    }
    return fs;
}

static bool stamps_equal(const struct file_stamp *a, const struct file_stamp *b) {
    return a->exists == b->exists &&
           a->sec == b->sec &&
           a->nsec == b->nsec &&
           a->size == b->size &&
           a->ino == b->ino;
}

static uint64_t fnv1a_mix(uint64_t h, const void *data, size_t len) {
    const uint8_t *p = (const uint8_t *)data;
    for (size_t i = 0; i < len; i++) {
        h ^= (uint64_t)p[i];
        h *= 1099511628211ULL;
    }
    return h;
}

static uint64_t fnv1a_mix_stamp(uint64_t h, const char *path) {
    struct file_stamp s = stat_stamp(path);
    h = fnv1a_mix(h, &s.exists, sizeof(s.exists));
    if (s.exists) {
        h = fnv1a_mix(h, &s.sec, sizeof(s.sec));
        h = fnv1a_mix(h, &s.nsec, sizeof(s.nsec));
        h = fnv1a_mix(h, &s.size, sizeof(s.size));
        h = fnv1a_mix(h, &s.ino, sizeof(s.ino));
    }
    return h;
}

static bool is_module_disabled(const char *mod_name) {
    char marker[MOJI_MAX_PATH_LEN];
    int n = snprintf(marker, sizeof(marker), "%s/%s/disable", MODULES_DIR, mod_name);
    if (n > 0 && (size_t)n < sizeof(marker) && access(marker, F_OK) == 0) {
        return true;
    }
    n = snprintf(marker, sizeof(marker), "%s/%s/remove", MODULES_DIR, mod_name);
    if (n > 0 && (size_t)n < sizeof(marker) && access(marker, F_OK) == 0) {
        return true;
    }
    return false;
}

static uint64_t compute_modules_fingerprint(void) {
    uint64_t h = 14695981039346656037ULL;
    h = fnv1a_mix_stamp(h, MODULES_DIR);
    h = fnv1a_mix_stamp(h, METAMODULE_MNT_DIR);

    DIR *mods = opendir(MODULES_DIR);
    if (!mods) {
        return h;
    }

    const char *roots[2] = { MODULES_DIR, METAMODULE_MNT_DIR };
    const char *subdirs[3] = { "system/fonts", "system/product/fonts", "product/fonts" };

    struct dirent *ent;
    while ((ent = readdir(mods)) != NULL) {
        if (ent->d_name[0] == '.') {
            continue;
        }
        bool disabled = is_module_disabled(ent->d_name);
        h = fnv1a_mix(h, ent->d_name, strlen(ent->d_name));
        h = fnv1a_mix(h, &disabled, sizeof(disabled));
        if (disabled) {
            continue;
        }
        for (size_t r = 0; r < 2; r++) {
            for (size_t d = 0; d < 3; d++) {
                char dir_path[MOJI_MAX_PATH_LEN];
                int n = snprintf(dir_path, sizeof(dir_path), "%s/%s/%s", roots[r], ent->d_name, subdirs[d]);
                if (n > 0 && (size_t)n < sizeof(dir_path)) {
                    h = fnv1a_mix_stamp(h, dir_path);
                }
            }
        }
    }
    closedir(mods);
    return h;
}

static void add_unique_font(struct font_cache *cache, const char *path) {
    if (cache->count >= MOJI_MAX_FONTS) {
        return;
    }
    size_t len = strlen(path);
    if (len == 0 || len >= MOJI_MAX_PATH_LEN || path[0] != '/') {
        return;
    }
    for (size_t i = 0; i < cache->count; i++) {
        if (strcmp(cache->paths[i], path) == 0) {
            return;
        }
    }
    memcpy(cache->paths[cache->count], path, len + 1);
    cache->count++;
}

static void refresh_config_locked(void) {
    struct file_stamp st = stat_stamp(LOADER_CONF_PATH);
    if (!st.exists) {
        moji_config_reset(&g_cfg);
        g_cfg_stamp = st;
        g_cfg_loaded = true;
        return;
    }
    if (g_cfg_loaded && stamps_equal(&st, &g_cfg_stamp)) {
        return;
    }

    moji_config_reset(&g_cfg);
    g_cfg_stamp = st;
    g_cfg_loaded = true;

    FILE *fp = fopen(LOADER_CONF_PATH, "r");
    if (!fp) {
        return;
    }
    char line[MOJI_MAX_PKG_LEN + 32];
    while (fgets(line, sizeof(line), fp) != NULL) {
        moji_config_parse_line(&g_cfg, line);
    }
    fclose(fp);
}

static void scan_module_font_dir(struct font_cache *cache, const char *dir_path, const char *target_prefix) {
    DIR *dir = opendir(dir_path);
    if (!dir) {
        return;
    }
    struct dirent *ent;
    char full[MOJI_MAX_PATH_LEN];
    while ((ent = readdir(dir)) != NULL) {
        if (ent->d_name[0] == '.') {
            continue;
        }
        if (!moji_is_font_filename(ent->d_name)) {
            continue;
        }
        int n = snprintf(full, sizeof(full), "%s/%s", target_prefix, ent->d_name);
        if (n > 0 && (size_t)n < sizeof(full)) {
            add_unique_font(cache, full);
        }
    }
    closedir(dir);
}

static void refresh_fonts_locked(void) {
    struct file_stamp m_stamp = stat_stamp(PRELOAD_LIST_PATH);
    uint64_t fp_hash = compute_modules_fingerprint();

    if (g_fonts.loaded &&
        stamps_equal(&g_fonts.manifest_stamp, &m_stamp) &&
        g_fonts.modules_fingerprint == fp_hash) {
        return;
    }

    g_fonts.count = 0;
    g_fonts.manifest_stamp = m_stamp;
    g_fonts.modules_fingerprint = fp_hash;
    g_fonts.loaded = true;

    /* 1. Manifest emitted by FontEngine (skip if font_engine module is disabled/removed). */
    if (!is_module_disabled("font_engine")) {
        FILE *fp = fopen(PRELOAD_LIST_PATH, "r");
        if (fp) {
            char line[MOJI_MAX_PATH_LEN + 8];
            while (fgets(line, sizeof(line), fp) != NULL) {
                moji_trim_inplace(line);
                if (line[0] == '/' && moji_is_font_filename(line)) {
                    add_unique_font(&g_fonts, line);
                }
            }
            fclose(fp);
        }
    }

    /* 2. Auto-scan all enabled modules (plus KernelSU meta-overlayfs ext4 mnt). */
    DIR *mods = opendir(MODULES_DIR);
    if (!mods) {
        return;
    }
    struct dirent *ent;
    while ((ent = readdir(mods)) != NULL) {
        if (ent->d_name[0] == '.') {
            continue;
        }
        if (is_module_disabled(ent->d_name)) {
            continue;
        }

        const char *roots[2] = { MODULES_DIR, METAMODULE_MNT_DIR };
        for (size_t r = 0; r < 2; r++) {
            char sys_dir[MOJI_MAX_PATH_LEN];
            int n = snprintf(sys_dir, sizeof(sys_dir), "%s/%s/system/fonts", roots[r], ent->d_name);
            if (n > 0 && (size_t)n < sizeof(sys_dir)) {
                scan_module_font_dir(&g_fonts, sys_dir, "/system/fonts");
            }

            char prd_dir[MOJI_MAX_PATH_LEN];
            n = snprintf(prd_dir, sizeof(prd_dir), "%s/%s/system/product/fonts", roots[r], ent->d_name);
            if (n > 0 && (size_t)n < sizeof(prd_dir)) {
                scan_module_font_dir(&g_fonts, prd_dir, "/product/fonts");
            }

            char top_prd_dir[MOJI_MAX_PATH_LEN];
            n = snprintf(top_prd_dir, sizeof(top_prd_dir), "%s/%s/product/fonts", roots[r], ent->d_name);
            if (n > 0 && (size_t)n < sizeof(top_prd_dir)) {
                scan_module_font_dir(&g_fonts, top_prd_dir, "/product/fonts");
            }
        }
    }
    closedir(mods);
    LOGI("indexed %zu font(s) for preload", g_fonts.count);
}

__attribute__((visibility("default")))
void zygisk_companion_entry(int client_fd) {
    moji_set_socket_timeout(client_fd, MOJI_IPC_TIMEOUT_MS);

    struct moji_ipc_request req;
    if (!moji_read_exact(client_fd, &req, sizeof(req)) || req.magic != MOJI_IPC_MAGIC) {
        return;
    }

    char proc_name[MOJI_MAX_PKG_LEN];
    if (req.pkg_len >= sizeof(proc_name)) {
        return;
    }
    if (req.pkg_len > 0 && !moji_read_exact(client_fd, proc_name, req.pkg_len)) {
        return;
    }
    proc_name[req.pkg_len] = '\0';

    struct moji_ipc_response resp;
    memset(&resp, 0, sizeof(resp));
    resp.magic = MOJI_IPC_MAGIC;

    /* Respect FontEngine watchdog recovery state immediately. */
    if (access(WATCHDOG_TRIPPED_PATH, F_OK) == 0) {
        resp.should_preload = 0;
        resp.count = 0;
        (void)moji_write_exact(client_fd, &resp, sizeof(resp));
        return;
    }

    pthread_mutex_lock(&g_lock);
    refresh_config_locked();
    bool allow = moji_should_preload_for_process(&g_cfg, proc_name);
    if (allow) {
        refresh_fonts_locked();
    }

    if (!allow || g_fonts.count == 0) {
        pthread_mutex_unlock(&g_lock);
        resp.should_preload = 0;
        resp.count = 0;
        (void)moji_write_exact(client_fd, &resp, sizeof(resp));
        return;
    }

    resp.should_preload = 1;
    resp.count = (uint32_t)g_fonts.count;
    if (!moji_write_exact(client_fd, &resp, sizeof(resp))) {
        pthread_mutex_unlock(&g_lock);
        return;
    }

    for (size_t i = 0; i < g_fonts.count; i++) {
        uint16_t plen = (uint16_t)strlen(g_fonts.paths[i]);
        if (!moji_write_exact(client_fd, &plen, sizeof(plen)) ||
            !moji_write_exact(client_fd, g_fonts.paths[i], plen)) {
            break;
        }
    }
    pthread_mutex_unlock(&g_lock);
}
