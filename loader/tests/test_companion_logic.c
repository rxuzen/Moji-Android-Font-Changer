/*
 * Host unit tests for FontLoader pure-C11 config parser & filtering logic.
 */
#include "companion_logic.h"

#include <assert.h>
#include <stdio.h>
#include <string.h>

static void test_font_filenames(void) {
    assert(moji_is_font_filename("Roboto-Regular.ttf"));
    assert(moji_is_font_filename("INTER.TTF"));
    assert(moji_is_font_filename("SourceSans.otf"));
    assert(moji_is_font_filename("NotoSansCJK.TTC"));
    assert(!moji_is_font_filename("fonts.xml"));
    assert(!moji_is_font_filename("font.ttf.bak"));
    assert(!moji_is_font_filename(""));
    assert(!moji_is_font_filename(".tf"));
}

static void test_trim_inplace(void) {
    char buf1[] = "   \t enabled = 1 \r\n";
    moji_trim_inplace(buf1);
    assert(strcmp(buf1, "enabled = 1") == 0);

    char buf2[] = "   \t\r\n  ";
    moji_trim_inplace(buf2);
    assert(strcmp(buf2, "") == 0);
}

static void test_config_parsing_and_modes(void) {
    struct moji_loader_config cfg;
    moji_config_reset(&cfg);

    /* Defaults: enabled, mode=all */
    assert(cfg.enabled);
    assert(cfg.mode == MOJI_MODE_ALL);
    assert(moji_should_preload_for_process(&cfg, "com.example.app"));
    assert(moji_should_preload_for_process(&cfg, "system_server"));

    /* Denylist with whitespace, comments, duplicates, and critical process protection */
    moji_config_parse_line(&cfg, "  # comment line  ");
    moji_config_parse_line(&cfg, "  mode = denylist \r\n");
    moji_config_parse_line(&cfg, "  pkg = com.bank.app  ");
    moji_config_parse_line(&cfg, "pkg=com.bank.app"); /* duplicate ignored */
    moji_config_parse_line(&cfg, "pkg=com.android.systemui"); /* critical override */

    assert(cfg.mode == MOJI_MODE_DENYLIST);
    assert(cfg.pkg_count == 2);
    assert(!moji_should_preload_for_process(&cfg, "com.bank.app"));
    assert(!moji_should_preload_for_process(&cfg, "com.bank.app:remote"));
    assert(moji_should_preload_for_process(&cfg, "com.other.app"));
    /* Critical processes are always preloaded when enabled */
    assert(moji_should_preload_for_process(&cfg, "com.android.systemui"));
    assert(moji_should_preload_for_process(&cfg, "com.android.systemui:screenshot"));
    assert(moji_should_preload_for_process(&cfg, "system_server"));

    /* Allowlist: empty fails safe to true */
    moji_config_reset(&cfg);
    moji_config_parse_line(&cfg, "mode=allowlist");
    assert(cfg.mode == MOJI_MODE_ALLOWLIST);
    assert(moji_should_preload_for_process(&cfg, "com.any.app"));

    /* Allowlist with entries */
    moji_config_parse_line(&cfg, "pkg=com.allowed.app");
    assert(moji_should_preload_for_process(&cfg, "com.allowed.app"));
    assert(moji_should_preload_for_process(&cfg, "com.allowed.app:service"));
    assert(!moji_should_preload_for_process(&cfg, "com.blocked.app"));
    assert(moji_should_preload_for_process(&cfg, "com.android.settings"));

    /* Disabled stops all preloading */
    moji_config_parse_line(&cfg, "enabled=false");
    assert(!cfg.enabled);
    assert(!moji_should_preload_for_process(&cfg, "com.allowed.app"));
    assert(!moji_should_preload_for_process(&cfg, "system_server"));
}

static void test_pkg_capacity_above_256(void) {
    struct moji_loader_config cfg;
    moji_config_reset(&cfg);
    moji_config_parse_line(&cfg, "mode=denylist");

    char line[64];
    for (int i = 0; i < 400; i++) {
        snprintf(line, sizeof(line), "pkg=com.example.pkg%d", i);
        moji_config_parse_line(&cfg, line);
    }
    assert(cfg.pkg_count == 400);
    assert(!moji_should_preload_for_process(&cfg, "com.example.pkg0"));
    assert(!moji_should_preload_for_process(&cfg, "com.example.pkg399"));
    assert(moji_should_preload_for_process(&cfg, "com.example.pkg400"));
}

static void test_isolated_uid_detection(void) {
    assert(!moji_is_isolated_uid(0));
    assert(!moji_is_isolated_uid(1000));       /* system */
    assert(!moji_is_isolated_uid(10250));      /* normal user 0 app */
    assert(!moji_is_isolated_uid(1010250));    /* normal user 10 app */
    assert(moji_is_isolated_uid(90000));       /* app zygote isolated */
    assert(moji_is_isolated_uid(99000));       /* standard isolated */
    assert(moji_is_isolated_uid(99999));       /* upper isolated bound */
    assert(moji_is_isolated_uid(1099012));     /* user 10 isolated */
    assert(!moji_is_isolated_uid(-1));
}

int main(void) {
    test_font_filenames();
    test_trim_inplace();
    test_config_parsing_and_modes();
    test_pkg_capacity_above_256();
    test_isolated_uid_detection();
    printf("FontLoader host C11 tests PASSED (5/5 suites).\n");
    return 0;
}
