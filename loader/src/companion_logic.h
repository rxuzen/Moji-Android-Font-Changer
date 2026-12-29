#ifndef MOJI_COMPANION_LOGIC_H
#define MOJI_COMPANION_LOGIC_H

/* Pure C11 config/filtering helpers (host-testable, no POSIX deps). */

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>

#ifndef MOJI_MAX_PKG_LEN
#define MOJI_MAX_PKG_LEN 256u
#endif

#define MOJI_MAX_FILTER_PKGS 1024u

enum moji_filter_mode {
    MOJI_MODE_ALL = 0,
    MOJI_MODE_DENYLIST = 1,
    MOJI_MODE_ALLOWLIST = 2,
};

struct moji_loader_config {
    bool enabled;
    bool skip_denylist;
    enum moji_filter_mode mode;
    size_t pkg_count;
    char pkgs[MOJI_MAX_FILTER_PKGS][MOJI_MAX_PKG_LEN];
};

static inline void moji_config_reset(struct moji_loader_config *cfg) {
    cfg->enabled = true;
    cfg->skip_denylist = true;
    cfg->mode = MOJI_MODE_ALL;
    cfg->pkg_count = 0;
}

static inline bool moji_ends_with_ci(const char *str, const char *suffix) {
    size_t slen = strlen(str);
    size_t xlen = strlen(suffix);
    if (slen < xlen) {
        return false;
    }
    const char *p = str + (slen - xlen);
    for (size_t i = 0; i < xlen; i++) {
        char a = p[i];
        char b = suffix[i];
        if (a >= 'A' && a <= 'Z') a = (char)(a - 'A' + 'a');
        if (b >= 'A' && b <= 'Z') b = (char)(b - 'A' + 'a');
        if (a != b) {
            return false;
        }
    }
    return true;
}

static inline bool moji_is_font_filename(const char *name) {
    return moji_ends_with_ci(name, ".ttf") ||
           moji_ends_with_ci(name, ".otf") ||
           moji_ends_with_ci(name, ".ttc");
}

static inline void moji_trim_inplace(char *line) {
    size_t start = 0;
    while (line[start] == ' ' || line[start] == '\t' || line[start] == '\r' || line[start] == '\n') {
        start++;
    }
    size_t len = strlen(line + start);
    if (start > 0) {
        memmove(line, line + start, len + 1);
    }
    while (len > 0 && (line[len - 1] == '\n' || line[len - 1] == '\r' || line[len - 1] == ' ' || line[len - 1] == '\t')) {
        line[--len] = '\0';
    }
}

static inline const char *moji_skip_ws(const char *s) {
    while (*s == ' ' || *s == '\t') {
        s++;
    }
    return s;
}

static inline void moji_config_parse_line(struct moji_loader_config *cfg, const char *raw_line) {
    char line[MOJI_MAX_PKG_LEN + 32];
    size_t n = strlen(raw_line);
    if (n >= sizeof(line)) {
        n = sizeof(line) - 1;
    }
    memcpy(line, raw_line, n);
    line[n] = '\0';
    moji_trim_inplace(line);

    if (line[0] == '\0' || line[0] == '#') {
        return;
    }

    char *eq = strchr(line, '=');
    if (!eq) {
        return;
    }
    *eq = '\0';
    char *key = line;
    char *val = eq + 1;
    moji_trim_inplace(key);
    moji_trim_inplace(val);

    if (strcmp(key, "enabled") == 0) {
        cfg->enabled = (strcmp(val, "0") != 0 && strcmp(val, "false") != 0);
    } else if (strcmp(key, "skip_denylist") == 0) {
        cfg->skip_denylist = (strcmp(val, "0") != 0 && strcmp(val, "false") != 0);
    } else if (strcmp(key, "mode") == 0) {
        if (strcmp(val, "denylist") == 0) {
            cfg->mode = MOJI_MODE_DENYLIST;
        } else if (strcmp(val, "allowlist") == 0) {
            cfg->mode = MOJI_MODE_ALLOWLIST;
        } else {
            cfg->mode = MOJI_MODE_ALL;
        }
    } else if (strcmp(key, "pkg") == 0 && cfg->pkg_count < MOJI_MAX_FILTER_PKGS) {
        size_t plen = strlen(val);
        if (plen > 0 && plen < MOJI_MAX_PKG_LEN) {
            for (size_t i = 0; i < cfg->pkg_count; i++) {
                if (strcmp(cfg->pkgs[i], val) == 0) {
                    return;
                }
            }
            memcpy(cfg->pkgs[cfg->pkg_count], val, plen + 1);
            cfg->pkg_count++;
        }
    }
}

static inline void moji_extract_base_pkg(const char *proc_name, char *out, size_t out_size) {
    size_t len = 0;
    while (proc_name[len] != '\0' && proc_name[len] != ':' && len + 1 < out_size) {
        out[len] = proc_name[len];
        len++;
    }
    out[len] = '\0';
}

static inline bool moji_package_matches_list(const struct moji_loader_config *cfg, const char *proc_name) {
    char base[MOJI_MAX_PKG_LEN];
    moji_extract_base_pkg(proc_name, base, sizeof(base));
    for (size_t i = 0; i < cfg->pkg_count; i++) {
        if (strcmp(cfg->pkgs[i], base) == 0 || strcmp(cfg->pkgs[i], proc_name) == 0) {
            return true;
        }
    }
    return false;
}

static inline bool moji_is_critical_system_process(const char *proc_name) {
    static const char *const k_critical[] = {
        "system_server",
        "com.android.systemui",
        "com.google.android.apps.nexuslauncher",
        "com.android.launcher3",
        "com.sec.android.app.launcher",
        "com.android.settings",
        "com.android.permissioncontroller",
    };

    char base[MOJI_MAX_PKG_LEN];
    moji_extract_base_pkg(proc_name, base, sizeof(base));

    size_t count = sizeof(k_critical) / sizeof(k_critical[0]);
    for (size_t i = 0; i < count; i++) {
        if (strcmp(base, k_critical[i]) == 0 || strcmp(proc_name, k_critical[i]) == 0) {
            return true;
        }
    }
    return false;
}

static inline bool moji_is_isolated_uid(int uid) {
    if (uid < 0) {
        return false;
    }
    int app_id = uid % 100000;
    return app_id >= 90000 && app_id <= 99999;
}

static inline bool moji_should_preload_for_process_ex(const struct moji_loader_config *cfg, const char *proc_name, bool on_denylist) {
    if (!cfg->enabled) {
        return false;
    }
    if (moji_is_critical_system_process(proc_name)) {
        return true;
    }
    if (cfg->skip_denylist && on_denylist) {
        return false;
    }
    if (cfg->mode == MOJI_MODE_ALL) {
        return true;
    }
    bool listed = moji_package_matches_list(cfg, proc_name);
    if (cfg->mode == MOJI_MODE_DENYLIST) {
        return !listed;
    }
    /* Empty allowlist fails safe to preload all. */
    if (cfg->pkg_count == 0) {
        return true;
    }
    return listed;
}

static inline bool moji_should_preload_for_process(const struct moji_loader_config *cfg, const char *proc_name) {
    return moji_should_preload_for_process_ex(cfg, proc_name, false);
}

#endif
