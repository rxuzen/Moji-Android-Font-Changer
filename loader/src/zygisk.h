#ifndef MOJI_ZYGISK_H
#define MOJI_ZYGISK_H

/*
 * Pure C11 Zygisk API v4 ABI header matching topjohnwu/Magisk zygisk.hpp.
 * Compatible with Magisk Zygisk, ZygiskNext, ReZygisk, and NeoZygisk.
 * Zero C++ runtime required.
 */

#include <jni.h>
#include <stdbool.h>
#include <stdint.h>
#include <sys/types.h>

#define ZYGISK_API_VERSION 4L

#ifdef __cplusplus
extern "C" {
#endif

enum zygisk_option {
    ZYGISK_OPT_FORCE_DENYLIST_UNMOUNT = 0,
    ZYGISK_OPT_DLCLOSE_MODULE_LIBRARY = 1,
};

enum zygisk_state_flag {
    ZYGISK_FLAG_PROCESS_GRANTED_ROOT = (1u << 0),
    ZYGISK_FLAG_PROCESS_ON_DENYLIST  = (1u << 1),
};

/* C++ reference fields in zygisk.hpp are pointers in the platform ABI. */
struct zygisk_app_specialize_args {
    /* Required arguments (guaranteed on all Android versions). */
    jint *uid;
    jint *gid;
    jintArray *gids;
    jint *runtime_flags;
    jobjectArray *rlimits;
    jint *mount_external;
    jstring *se_info;
    jstring *nice_name;
    jstring *instruction_set;
    jstring *app_data_dir;

    /* Optional arguments (check for NULL before dereferencing). */
    jintArray *fds_to_ignore;
    jboolean *is_child_zygote;
    jboolean *is_top_app;
    jobjectArray *pkg_data_info_list;
    jobjectArray *whitelisted_data_info_list;
    jboolean *mount_data_dirs;
    jboolean *mount_storage_dirs;
    jboolean *mount_sysprop_overrides;
};

struct zygisk_server_specialize_args {
    jint *uid;
    jint *gid;
    jintArray *gids;
    jint *runtime_flags;
    jlong *permitted_capabilities;
    jlong *effective_capabilities;
};

struct zygisk_module_abi {
    long api_version;
    void *impl;
    void (*pre_app_specialize)(void *impl, struct zygisk_app_specialize_args *args);
    void (*post_app_specialize)(void *impl, const struct zygisk_app_specialize_args *args);
    void (*pre_server_specialize)(void *impl, struct zygisk_server_specialize_args *args);
    void (*post_server_specialize)(void *impl, const struct zygisk_server_specialize_args *args);
};

struct zygisk_api_table {
    void *impl;
    bool (*register_module)(struct zygisk_api_table *table, struct zygisk_module_abi *abi);
    void (*hook_jni_native_methods)(JNIEnv *env, const char *class_name, JNINativeMethod *methods, int num_methods);
    void (*plt_hook_register)(dev_t dev, ino_t ino, const char *symbol, void *new_func, void **old_func);
    bool (*exempt_fd)(int fd);
    bool (*plt_hook_commit)(void);
    int (*connect_companion)(void *impl);
    void (*set_option)(void *impl, int opt);
    int (*get_module_dir)(void *impl);
    uint32_t (*get_flags)(void *impl);
};

__attribute__((visibility("default")))
void zygisk_module_entry(struct zygisk_api_table *table, JNIEnv *env);

__attribute__((visibility("default")))
void zygisk_companion_entry(int client_fd);

#ifdef __cplusplus
}
#endif

#endif /* MOJI_ZYGISK_H */
