/*
 * Moji FontLoader — Stealth pure-C11 Zygisk preloader.
 *
 * Design:
 * - Zero PLT or JNI hooks (zero inline/GOT modifications).
 * - Immediately sets DLCLOSE_MODULE_LIBRARY so zero mappings linger in /proc/self/maps.
 * - Preloads active custom fonts before DenyList / KernelSU umount tears down overlays.
 * - Skips isolated sandbox processes (UID app_id 90000..99999) and child zygotes.
 * - Zero app-process logcat output in release builds; strictly clears any JNI exception.
 */

#include "companion_logic.h"
#include "protocol.h"
#include "zygisk.h"

#include <string.h>
#include <unistd.h>

#ifdef MOJI_DEBUG
#include <android/log.h>
#define MOJI_LOG_TAG "MojiFL"
#define MOJI_LOGW(...) __android_log_print(ANDROID_LOG_WARN, MOJI_LOG_TAG, __VA_ARGS__)
#else
#define MOJI_LOGW(...) ((void)0)
#endif

static struct zygisk_api_table *g_api = NULL;
static JNIEnv *g_env = NULL;

static void clear_jni_exception(JNIEnv *env) {
    if ((*env)->ExceptionCheck(env)) {
        (*env)->ExceptionClear(env);
    }
}

static jmethodID resolve_warmup_method(JNIEnv *env, jclass *out_cls) {
    jclass cls = (*env)->FindClass(env, "android/graphics/Typeface");
    if (!cls) {
        clear_jni_exception(env);
        return NULL;
    }

    jmethodID mid = (*env)->GetStaticMethodID(env, cls, "nativeWarmUpCache", "(Ljava/lang/String;)V");
    if (!mid) {
        clear_jni_exception(env);
        /* Fallback for potential future Android framework method signatures. */
        mid = (*env)->GetStaticMethodID(env, cls, "preloadFontFile", "(Ljava/lang/String;)V");
        if (!mid) {
            clear_jni_exception(env);
            (*env)->DeleteLocalRef(env, cls);
            return NULL;
        }
    }
    *out_cls = cls;
    return mid;
}

static void warm_up_fonts_from_companion(const char *proc_name) {
    if (!g_api || !g_env || !g_api->connect_companion) {
        return;
    }

    int fd = g_api->connect_companion(g_api->impl);
    if (fd < 0) {
        return;
    }
    moji_set_socket_timeout(fd, MOJI_IPC_TIMEOUT_MS);

    size_t plen = strlen(proc_name);
    if (plen >= MOJI_MAX_PKG_LEN) {
        plen = MOJI_MAX_PKG_LEN - 1;
    }

    struct moji_ipc_request req;
    req.magic = MOJI_IPC_MAGIC;
    req.flags = g_api->get_flags ? g_api->get_flags(g_api->impl) : 0u;
    req.pkg_len = (uint16_t)plen;
    req.reserved = 0;

    if (!moji_write_exact(fd, &req, sizeof(req)) ||
        (plen > 0 && !moji_write_exact(fd, proc_name, plen))) {
        close(fd);
        return;
    }

    struct moji_ipc_response resp;
    if (!moji_read_exact(fd, &resp, sizeof(resp)) ||
        resp.magic != MOJI_IPC_MAGIC ||
        !resp.should_preload ||
        resp.count == 0 ||
        resp.count > MOJI_MAX_FONTS) {
        close(fd);
        return;
    }

    jclass typeface_cls = NULL;
    jmethodID warmup_mid = resolve_warmup_method(g_env, &typeface_cls);
    if (!warmup_mid || !typeface_cls) {
        close(fd);
        return;
    }

    char path[MOJI_MAX_PATH_LEN];
    for (uint32_t i = 0; i < resp.count; i++) {
        uint16_t path_len = 0;
        if (!moji_read_exact(fd, &path_len, sizeof(path_len)) ||
            path_len == 0 ||
            path_len >= sizeof(path)) {
            break;
        }
        if (!moji_read_exact(fd, path, path_len)) {
            break;
        }
        path[path_len] = '\0';

        if (access(path, R_OK) != 0) {
            MOJI_LOGW("font not readable before umount: %s", path);
            continue;
        }

        jstring jpath = (*g_env)->NewStringUTF(g_env, path);
        if (!jpath) {
            clear_jni_exception(g_env);
            continue;
        }
        (*g_env)->CallStaticVoidMethod(g_env, typeface_cls, warmup_mid, jpath);
        clear_jni_exception(g_env);
        (*g_env)->DeleteLocalRef(g_env, jpath);
    }

    (*g_env)->DeleteLocalRef(g_env, typeface_cls);
    close(fd);
}

static void on_pre_app_specialize(void *impl, struct zygisk_app_specialize_args *args) {
    (void)impl;
    if (g_api && g_api->set_option) {
        g_api->set_option(g_api->impl, ZYGISK_OPT_DLCLOSE_MODULE_LIBRARY);
    }
    if (!g_env || !args) {
        return;
    }
    if (args->is_child_zygote && *(args->is_child_zygote)) {
        return;
    }
    if (args->uid && moji_is_isolated_uid((int)(*(args->uid)))) {
        return;
    }
    if (!args->nice_name || !*(args->nice_name)) {
        return;
    }

    jstring jname = *(args->nice_name);
    const char *proc_name = (*g_env)->GetStringUTFChars(g_env, jname, NULL);
    if (!proc_name) {
        clear_jni_exception(g_env);
        return;
    }

    warm_up_fonts_from_companion(proc_name);
    (*g_env)->ReleaseStringUTFChars(g_env, jname, proc_name);
}

static void on_post_app_specialize(void *impl, const struct zygisk_app_specialize_args *args) {
    (void)impl;
    (void)args;
}

static void on_pre_server_specialize(void *impl, struct zygisk_server_specialize_args *args) {
    (void)impl;
    (void)args;
    if (g_api && g_api->set_option) {
        g_api->set_option(g_api->impl, ZYGISK_OPT_DLCLOSE_MODULE_LIBRARY);
    }
    warm_up_fonts_from_companion("system_server");
}

static void on_post_server_specialize(void *impl, const struct zygisk_server_specialize_args *args) {
    (void)impl;
    (void)args;
}

static int g_module_instance = 1;

static struct zygisk_module_abi g_module_abi = {
    .api_version = ZYGISK_API_VERSION,
    .impl = &g_module_instance,
    .pre_app_specialize = on_pre_app_specialize,
    .post_app_specialize = on_post_app_specialize,
    .pre_server_specialize = on_pre_server_specialize,
    .post_server_specialize = on_post_server_specialize,
};

__attribute__((visibility("default")))
void zygisk_module_entry(struct zygisk_api_table *table, JNIEnv *env) {
    if (!table || !env || !table->register_module) {
        return;
    }
    g_api = table;
    g_env = env;
    (void)table->register_module(table, &g_module_abi);
}
