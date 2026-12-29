(() => {
  'use strict';

  const BIN = '/data/adb/modules/font_engine/bin/font-engine';
  const STATE_DIR = '/data/adb/font_engine';
  const CONFIG_PATH = STATE_DIR + '/config.toml';
  const LOADER_CONF = STATE_DIR + '/loader.conf';
  const MOD_FONTS_DIR = '/data/adb/modules/font_engine/system/fonts';
  const MOJI_ROOT = '/sdcard/Moji';
  const MOJI_BACKUP = MOJI_ROOT + '/Backup';
  const SEP = ' \u25AA ';

  const ROLES = {
    sans: { key: 'sans', toml: 'sans_serif', enumName: 'sans_serif', label: 'Sans', defaultDir: MOJI_ROOT + '/Sans', staticDir: MOJI_ROOT + '/Sans/Static' },
    serif: { key: 'serif', toml: 'serif', enumName: 'serif', label: 'Serif', defaultDir: MOJI_ROOT + '/Serif', staticDir: MOJI_ROOT + '/Serif/Static' },
    mono: { key: 'mono', toml: 'monospace', enumName: 'monospace', label: 'Mono', defaultDir: MOJI_ROOT + '/Mono', staticDir: MOJI_ROOT + '/Mono/Static' }
  };

  const el = (id) => document.getElementById(id);

  const inspectCache = new Map();

  const state = {
    romFamily: 'generic_aosp',
    isOneUi: false,
    rootManager: 'Root',
    metamoduleName: '',
    metamoduleOk: true,
    watchdogTripped: false,
    watchdogReason: '',
    watchdogEnabled: true,
    gmsEnabled: false,
    loaderEnabled: true,
    skipDenyList: true,
    loaderExtraLines: [],
    appliedPendingReboot: false,
    appliedCount: 0,
    fonts: {
      sans: { path: ROLES.sans.defaultDir, preferStatic: false, hasFonts: false, badge: 'Stock', sub: 'Stock system font', active: false },
      serif: { path: ROLES.serif.defaultDir, preferStatic: false, hasFonts: false, badge: 'Stock', sub: 'Stock system font', active: false },
      mono: { path: ROLES.mono.defaultDir, preferStatic: false, hasFonts: false, badge: 'Stock', sub: 'Stock system font', active: false }
    },
    picker: {
      role: 'sans',
      dir: ROLES.sans.defaultDir,
      query: '',
      dirs: [],
      files: [],
      expandedZip: null,
      selectedPath: null,
      selectedPreferStatic: false,
      selectedLabel: ''
    },
    weight: 400,
    smartOneUiMode: true,
    replaceSecNum: false,
    autoTnumSecNum: true,
    pixelPreset: 'replace_all',
    replaceLockscreenClock: false,
    restoreArmed: false,
    busy: false
  };

  let cbSeq = 0;
  let toastTimer = null;
  let restoreTimer = null;

  function showToast(msg) {
    if (window.ksu && typeof window.ksu.toast === 'function') {
      try { window.ksu.toast(String(msg)); } catch (_) {}
    }
    const t = el('toast');
    t.textContent = String(msg);
    t.classList.add('show');
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => t.classList.remove('show'), 2600);
  }

  function shQuote(s) {
    return "'" + String(s).replace(/'/g, "'\\''") + "'";
  }

  function execRoot(cmd) {
    return new Promise((resolve) => {
      if (!window.ksu || typeof window.ksu.exec !== 'function') {
        resolve({ errno: 127, stdout: '', stderr: 'Preview mode (no KernelSU bridge)' });
        return;
      }
      const cb = '__moji_cb_' + (++cbSeq);
      window[cb] = (errno, stdout, stderr) => {
        delete window[cb];
        resolve({
          errno: Number(errno) || 0,
          stdout: String(stdout || ''),
          stderr: String(stderr || '')
        });
      };
      try {
        window.ksu.exec(cmd, '{}', cb);
      } catch (err) {
        delete window[cb];
        resolve({ errno: 1, stdout: '', stderr: String(err) });
      }
    });
  }

  function extractJson(text) {
    const start = text.indexOf('{');
    const end = text.lastIndexOf('}');
    if (start < 0 || end <= start) return null;
    try {
      return JSON.parse(text.slice(start, end + 1));
    } catch (_) {
      return null;
    }
  }

  function formatRomLabel(family) {
    if (family === 'one_ui') return 'One UI';
    if (family === 'pixel' || family === 'pixel_m3e' || family === 'aosp_pixel_m3e') return 'Pixel';
    return 'AOSP';
  }

  function formatRootLabel(rm) {
    if (rm === 'kernel_su') return 'KernelSU';
    if (rm === 'a_patch' || rm === 'apatch') return 'APatch';
    if (rm === 'magisk') return 'Magisk';
    return '';
  }

  function formatBytes(bytes) {
    const n = Number(bytes) || 0;
    if (n < 1024) return n + ' B';
    if (n < 1024 * 1024) return (n / 1024).toFixed(0) + ' KB';
    return (n / (1024 * 1024)).toFixed(1) + ' MB';
  }

  function baseName(path) {
    const clean = String(path || '').replace(/\/+$/, '');
    const idx = clean.lastIndexOf('/');
    return idx >= 0 ? clean.slice(idx + 1) : (clean || 'Storage');
  }

  function parentDir(path) {
    const clean = String(path || '').replace(/\/+$/, '');
    if (!clean || clean === '/' || clean === '/sdcard') return '/sdcard';
    const idx = clean.lastIndexOf('/');
    return idx <= 0 ? '/sdcard' : clean.slice(0, idx);
  }

  function isStaticPath(p) {
    const lower = String(p || '').replace(/\\/g, '/').toLowerCase();
    return lower.endsWith('/static') || lower.endsWith('/static/');
  }

  function parseFamilySection(raw, tomlName) {
    const re = new RegExp('\\[families\\.' + tomlName + '\\]([\\s\\S]*?)(?=\\n\\[|$)');
    const m = raw.match(re);
    if (!m) return null;
    const body = m[1];
    const enM = body.match(/^\s*enabled\s*=\s*(true|false)/m);
    const srcM = body.match(/^\s*source\s*=\s*"([^"]*)"/m);
    const stM = body.match(/^\s*prefer_static\s*=\s*(true|false)/m);
    return {
      enabled: enM ? enM[1] === 'true' : true,
      source: srcM ? srcM[1].trim() : '',
      preferStatic: stM ? stM[1] === 'true' : false
    };
  }

  function parseConfigToml(raw) {
    const numMatch = (key) => {
      const m = raw.match(new RegExp('^\\s*' + key + '\\s*=\\s*([0-9.]+)', 'm'));
      return m ? parseFloat(m[1]) : null;
    };
    const boolMatch = (key) => {
      const m = raw.match(new RegExp('^\\s*' + key + '\\s*=\\s*(true|false)', 'm'));
      return m ? m[1] === 'true' : null;
    };
    const strMatch = (key) => {
      const m = raw.match(new RegExp('^\\s*' + key + '\\s*=\\s*"([^"]*)"', 'm'));
      return m ? m[1] : null;
    };

    const wght = numMatch('wght');
    if (wght !== null && !Number.isNaN(wght)) {
      state.weight = wght >= 450 ? 500 : 400;
    } else if (boolMatch('bold_text') === true) {
      state.weight = 500;
    } else {
      state.weight = 400;
    }

    const smart = boolMatch('smart_oneui_mode');
    if (smart !== null) state.smartOneUiMode = smart;
    const secNum = boolMatch('replace_sec_num');
    if (secNum !== null) state.replaceSecNum = secNum;
    const autoTnum = boolMatch('auto_tnum_sec_num');
    if (autoTnum !== null) state.autoTnumSecNum = autoTnum;

    const preset = strMatch('pixel_preset');
    if (preset && ['replace_all', 'hybrid', 'keep_google_sans'].includes(preset)) {
      state.pixelPreset = preset;
    }
    const clock = boolMatch('replace_lockscreen_clock');
    if (clock !== null) state.replaceLockscreenClock = clock;

    Object.values(ROLES).forEach((roleDef) => {
      const parsed = parseFamilySection(raw, roleDef.toml);
      if (parsed) {
        if (!parsed.enabled) {
          state.fonts[roleDef.key].path = '';
          state.fonts[roleDef.key].preferStatic = false;
        } else if (parsed.source) {
          state.fonts[roleDef.key].path = parsed.source;
          state.fonts[roleDef.key].preferStatic = parsed.preferStatic || isStaticPath(parsed.source);
        }
      }
    });
  }

  function buildConfigToml() {
    const lines = [
      'schema_version = 1',
      'profile_name = "Moji WebUI"',
      '',
      '[processing]',
      'line_height = 1.00',
      'otl_features = []',
      'normalize_vf_defaults = true',
      'bold_text = ' + (state.weight >= 500 ? 'true' : 'false'),
      'ttc_spoof = false'
    ];
    if (state.weight > 400) {
      lines.push('', '[processing.vf_default_axes]', 'wght = ' + state.weight.toFixed(2));
    }
    lines.push(
      '',
      '[aosp]',
      'pixel_preset = "' + state.pixelPreset + '"',
      'replace_lockscreen_clock = ' + (state.replaceLockscreenClock ? 'true' : 'false'),
      'gms_font_guard = ' + (state.gmsEnabled ? 'true' : 'false'),
      'patch_fonts_xml = true',
      'patch_font_fallback_xml = true',
      '',
      '[oneui]',
      'smart_oneui_mode = ' + (state.smartOneUiMode ? 'true' : 'false'),
      'replace_sec_num = ' + (state.replaceSecNum ? 'true' : 'false'),
      'patch_fonts_additional = true',
      'auto_tnum_sec_num = ' + (state.autoTnumSecNum ? 'true' : 'false'),
      ''
    );

    Object.values(ROLES).forEach((roleDef) => {
      const f = state.fonts[roleDef.key];
      const active = Boolean(f.path && f.hasFonts);
      lines.push('[families.' + roleDef.toml + ']');
      lines.push('enabled = ' + (active ? 'true' : 'false'));
      if (active) {
        lines.push('source = "' + f.path.replace(/"/g, '\\"') + '"');
        lines.push('prefer_static = ' + (f.preferStatic || isStaticPath(f.path) ? 'true' : 'false'));
      }
      lines.push('');
    });

    return lines.join('\n');
  }

  function parseLoaderConf(raw) {
    state.loaderEnabled = true;
    state.skipDenyList = true;
    const extras = [];
    raw.split(/\r?\n/).forEach((line) => {
      const t = line.trim();
      if (!t) return;
      if (t.startsWith('enabled=')) {
        const v = t.slice(8).trim();
        state.loaderEnabled = v !== '0' && v !== 'false';
      } else if (t.startsWith('skip_denylist=')) {
        const v = t.slice(14).trim();
        state.skipDenyList = v !== '0' && v !== 'false';
      } else if (!t.startsWith('#')) {
        extras.push(t);
      }
    });
    state.loaderExtraLines = extras;
  }

  async function writeLoaderConf() {
    const lines = [
      'enabled=' + (state.loaderEnabled ? '1' : '0'),
      'skip_denylist=' + (state.skipDenyList ? '1' : '0')
    ];
    if (state.loaderExtraLines.some((l) => l.startsWith('mode='))) {
      lines.push(...state.loaderExtraLines);
    } else {
      lines.push('mode=all', ...state.loaderExtraLines);
    }
    const payload = lines.join('\n') + '\n';
    const cmd = 'mkdir -p ' + STATE_DIR + ' && chmod 0700 ' + STATE_DIR +
      ' && printf %s ' + shQuote(payload) + ' > ' + LOADER_CONF +
      ' && chmod 0600 ' + LOADER_CONF;
    return execRoot(cmd);
  }

  async function ensureMojiFolders() {
    await execRoot(
      'mkdir -p ' +
      shQuote(ROLES.sans.staticDir) + ' ' +
      shQuote(ROLES.serif.staticDir) + ' ' +
      shQuote(ROLES.mono.staticDir) + ' ' +
      shQuote(MOJI_BACKUP) + ' 2>/dev/null || true'
    );
  }

  async function inspectPath(path) {
    if (!path) return null;
    if (inspectCache.has(path)) return inspectCache.get(path);
    const res = await execRoot(BIN + ' --json inspect ' + shQuote(path) + ' 2>/dev/null');
    if (res.errno !== 0) return null;
    const data = extractJson(res.stdout);
    if (data && Array.isArray(data.fonts)) {
      inspectCache.set(path, data.fonts);
      return data.fonts;
    }
    return null;
  }

  function isDecorativeName(name) {
    const low = String(name || '').toLowerCase();
    return ['pixel', 'dot', 'grid', 'line', 'triangle', 'circle', 'square', 'heart', 'emoji']
      .some((t) => low.includes(t));
  }

  function summarizeForRole(fonts, roleKey) {
    if (!fonts || fonts.length === 0) return null;
    const roleEnum = ROLES[roleKey].enumName;
    const exact = fonts.filter((f) => f.recommended_slot === roleEnum);
    const pool = exact.length > 0 ? exact : fonts;

    const vfs = pool.filter((f) => f.is_variable);
    const statics = pool.filter((f) => !f.is_variable);

    let vfOption = null;
    if (vfs.length > 0) {
      const uprights = vfs.filter((f) => !f.is_italic);
      const candidates = uprights.length > 0 ? uprights : vfs;
      candidates.sort((a, b) => {
        const aw = (a.axes || []).some((x) => x.tag === 'wght') ? 0 : 1;
        const bw = (b.axes || []).some((x) => x.tag === 'wght') ? 0 : 1;
        if (aw !== bw) return aw - bw;
        const ad = isDecorativeName(a.family_name) ? 1 : 0;
        const bd = isDecorativeName(b.family_name) ? 1 : 0;
        if (ad !== bd) return ad - bd;
        return a.family_name.length - b.family_name.length;
      });
      const up = candidates[0];
      const hasIt = vfs.some(
        (f) => f.is_italic && f.family_name.toLowerCase() === up.family_name.toLowerCase()
      );
      const axes = (up.axes || []).filter((x) => x.tag !== 'ital');
      const axisText = axes.length > 0
        ? axes.slice(0, 2).map((x) => x.tag + ' ' + Math.round(x.min) + '-' + Math.round(x.max)).join(SEP)
        : 'Variable';
      const detailParts = [up.family_name, axisText];
      if (hasIt) detailParts.push('+ Italic');
      vfOption = {
        family: up.family_name,
        badge: 'VF',
        detail: detailParts.join(SEP)
      };
    }

    let staticOption = null;
    if (statics.length > 0) {
      const counts = new Map();
      statics.forEach((f) => {
        const k = f.family_name;
        counts.set(k, (counts.get(k) || 0) + 1);
      });
      const bestFam = Array.from(counts.entries()).sort((a, b) => {
        const ad = isDecorativeName(a[0]) ? 1 : 0;
        const bd = isDecorativeName(b[0]) ? 1 : 0;
        if (ad !== bd) return ad - bd;
        return b[1] - a[1];
      })[0][0];
      const famFaces = statics.filter((f) => f.family_name === bestFam);
      const uniqueKeys = new Set(
        famFaces.map((f) => Math.round(f.weight_class / 100) * 100 + (f.is_italic ? 'i' : 'n'))
      );
      const hasIt = famFaces.some((f) => f.is_italic);
      const ext = famFaces.some((f) => String(f.source_name || '').toLowerCase().endsWith('.ttf')) ? 'TTF' : 'OTF';
      const countText = uniqueKeys.size === 1
        ? (famFaces[0].weight_class + ' ' + (famFaces[0].is_italic ? 'Italic' : 'Regular'))
        : (uniqueKeys.size + ' ' + ext + ' weights' + (hasIt ? SEP + 'Upright + Italic' : ''));
      staticOption = {
        family: bestFam,
        badge: 'Static',
        detail: famFaces.length === 1 ? (bestFam + SEP + countText) : countText,
        shortDetail: bestFam + SEP + countText
      };
    }

    const roleSet = new Set();
    fonts.forEach((f) => {
      if (f.recommended_slot === 'sans_serif') roleSet.add('Sans');
      else if (f.recommended_slot === 'serif') roleSet.add('Serif');
      else if (f.recommended_slot === 'monospace') roleSet.add('Mono');
    });

    return { vfOption, staticOption, roles: Array.from(roleSet) };
  }

  async function inspectAppliedFallback(roleKey) {
    const prefix = 'Moji_' + ROLES[roleKey].enumName + '_';
    const cmd = 'for f in ' + shQuote(MOD_FONTS_DIR) + '/' + prefix + '*.ttf ' +
      shQuote(MOD_FONTS_DIR) + '/' + prefix + '*.otf ' +
      shQuote(MOD_FONTS_DIR) + '/' + prefix + '*.ttc; do ' +
      '[ -f "$f" ] && printf "%s\\n" "$f"; done';
    const res = await execRoot(cmd);
    const paths = res.stdout.split(/\r?\n/).map((s) => s.trim()).filter(Boolean);
    if (paths.length === 0) return null;
    const args = paths.map(shQuote).join(' ');
    const ins = await execRoot(BIN + ' --json inspect ' + args + ' 2>/dev/null');
    if (ins.errno !== 0) return null;
    const data = extractJson(ins.stdout);
    if (data && Array.isArray(data.fonts) && data.fonts.length > 0) {
      return { fonts: data.fonts, isStatic: !paths.some((p) => /_VF\./i.test(p)) };
    }
    return null;
  }

  async function scanRole(roleKey) {
    const f = state.fonts[roleKey];
    const path = (f.path || '').trim();
    if (!path) {
      const applied = await inspectAppliedFallback(roleKey);
      if (applied) {
        const info = summarizeForRole(applied.fonts, roleKey);
        const chosen = (applied.isStatic && info.staticOption) ? info.staticOption : (info.vfOption || info.staticOption);
        if (chosen) {
          f.hasFonts = true;
          f.active = true;
          f.badge = chosen.badge;
          f.sub = (chosen.shortDetail || chosen.detail) + SEP + 'Applied';
          return;
        }
      }
      f.hasFonts = false;
      f.active = false;
      f.badge = 'Stock';
      f.sub = 'Stock system font';
      return;
    }

    const fonts = await inspectPath(path);
    if (!fonts || fonts.length === 0) {
      const applied = await inspectAppliedFallback(roleKey);
      if (applied) {
        const info = summarizeForRole(applied.fonts, roleKey);
        const chosen = (applied.isStatic && info.staticOption) ? info.staticOption : (info.vfOption || info.staticOption);
        if (chosen) {
          f.hasFonts = true;
          f.active = true;
          f.badge = chosen.badge;
          f.sub = (chosen.shortDetail || chosen.detail) + SEP + 'Applied';
          return;
        }
      }
      f.hasFonts = false;
      f.active = false;
      f.badge = 'Stock';
      f.sub = 'Stock system font';
      return;
    }

    const info = summarizeForRole(fonts, roleKey);
    const wantStatic = f.preferStatic || isStaticPath(path);
    const chosen = (wantStatic && info.staticOption) ? info.staticOption : (info.vfOption || info.staticOption);
    if (!chosen) {
      f.hasFonts = false;
      f.active = false;
      f.badge = 'Stock';
      f.sub = 'Stock system font';
      return;
    }
    f.hasFonts = true;
    f.active = true;
    f.badge = chosen.badge;
    f.sub = chosen.shortDetail || chosen.detail;
  }

  async function scanAllRoles() {
    await Promise.all([scanRole('sans'), scanRole('serif'), scanRole('mono')]);
    render();
  }

  function renderStatusPill() {
    const pill = el('statusPill');
    const st = el('statusState');
    const det = el('statusDetail');
    const cnt = el('statusCount');
    const clr = el('clearWatchdogBtn');

    pill.classList.remove('warn');
    cnt.classList.add('hidden');
    clr.classList.add('hidden');

    if (state.watchdogTripped) {
      pill.classList.add('warn');
      st.textContent = 'Watchdog tripped';
      det.textContent = state.watchdogReason ? (SEP + state.watchdogReason) : (SEP + 'Module disabled');
      clr.classList.remove('hidden');
      return;
    }

    if (!state.metamoduleOk) {
      pill.classList.add('warn');
      st.textContent = 'Action needed';
      det.textContent = SEP + 'Install a mount metamodule';
      return;
    }

    const activeCount = Object.values(state.fonts).filter((f) => f.hasFonts).length;
    if (state.appliedPendingReboot) {
      st.textContent = 'Applied';
      det.textContent = SEP + 'Reboot to finish';
      cnt.textContent = state.appliedCount + (state.appliedCount === 1 ? ' font' : ' fonts');
      cnt.classList.remove('hidden');
      return;
    }

    if (activeCount > 0) {
      st.textContent = 'Ready';
      det.textContent = SEP + activeCount + (activeCount === 1 ? ' family selected' : ' families selected');
      cnt.textContent = activeCount + '/3';
      cnt.classList.remove('hidden');
    } else {
      st.textContent = 'Stock';
      det.textContent = SEP + 'Add fonts to /sdcard/Moji';
    }
  }

  function render() {
    const parts = [formatRomLabel(state.romFamily)];
    const rootLabel = formatRootLabel(state.rootManager);
    if (rootLabel) parts.push(rootLabel);
    if (state.metamoduleName) parts.push(state.metamoduleName);
    el('statusSummary').textContent = parts.join(SEP);

    renderStatusPill();

    Object.values(ROLES).forEach((roleDef) => {
      const f = state.fonts[roleDef.key];
      const badgeEl = el(roleDef.key + 'Badge');
      badgeEl.textContent = f.badge;
      badgeEl.classList.toggle('active', f.active);
      el(roleDef.key + 'Sub').textContent = f.sub;
      el(roleDef.key + 'Row').classList.toggle('has-font', f.hasFonts);
      el(roleDef.key + 'Clear').classList.toggle('hidden', !f.hasFonts);
      el(roleDef.key + 'Chev').classList.toggle('hidden', f.hasFonts);
    });

    el('weightPresets').querySelectorAll('.seg-btn').forEach((b) => {
      b.classList.toggle('active', Number(b.dataset.weight) === state.weight);
    });

    el('oneuiSection').classList.toggle('hidden', !state.isOneUi);
    el('pixelSection').classList.toggle('hidden', state.isOneUi);

    el('smartOneUiToggle').checked = state.smartOneUiMode;
    el('replaceSecNumToggle').checked = state.replaceSecNum;
    el('autoTnumRow').classList.toggle('hidden', !state.replaceSecNum);
    el('autoTnumToggle').checked = state.autoTnumSecNum;

    el('pixelPresetGroup').querySelectorAll('.seg-btn').forEach((b) => {
      b.classList.toggle('active', b.dataset.preset === state.pixelPreset);
    });
    el('lockscreenClockToggle').checked = state.replaceLockscreenClock;

    el('gmsToggle').checked = state.gmsEnabled;
    el('loaderToggle').checked = state.loaderEnabled;
    el('skipDenyListRow').classList.toggle('hidden', !state.loaderEnabled);
    el('skipDenyListToggle').checked = state.skipDenyList;
    el('watchdogToggle').checked = state.watchdogEnabled;

    const applyBtn = el('applyBtn');
    const applyLabel = el('applyLabel');
    const rebootBtn = el('rebootBtn');
    applyBtn.disabled = state.busy;
    applyLabel.textContent = state.busy ? 'Applying...' : 'Apply';
    if (state.appliedPendingReboot) {
      applyBtn.className = 'btn btn-tonal';
      rebootBtn.className = 'btn btn-primary';
    } else {
      applyBtn.className = 'btn btn-primary';
      rebootBtn.className = 'btn btn-tonal';
    }
  }

  async function openPicker(roleKey) {
    const roleDef = ROLES[roleKey];
    const cur = state.fonts[roleKey];
    state.picker.role = roleKey;
    state.picker.query = '';
    state.picker.expandedZip = null;
    state.picker.selectedPath = cur.hasFonts ? cur.path : null;
    state.picker.selectedPreferStatic = cur.preferStatic;
    state.picker.selectedLabel = cur.hasFonts ? (cur.sub.split(SEP)[0] + ' (' + cur.badge + ')') : '';
    el('pickerSearch').value = '';
    el('pickerTitle').textContent = 'Pick ' + roleDef.label + ' Font';

    const startDir = !cur.path
      ? roleDef.defaultDir
      : (/\.(zip|ttf|otf|ttc)$/i.test(cur.path) ? parentDir(cur.path) : cur.path);

    el('pickerModal').classList.remove('hidden');
    await loadPickerDir(startDir);
  }

  function closePicker() {
    el('pickerModal').classList.add('hidden');
  }

  function renderPickerRoots() {
    const roleDef = ROLES[state.picker.role];
    const chips = [
      { label: roleDef.label, path: roleDef.defaultDir },
      { label: 'Static', path: roleDef.staticDir },
      { label: 'Download', path: '/sdcard/Download' },
      { label: 'Storage', path: '/sdcard' }
    ];
    const wrap = el('pickerRoots');
    wrap.innerHTML = '';
    chips.forEach((c) => {
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'chip' + (state.picker.dir === c.path ? ' active' : '');
      btn.textContent = c.label;
      btn.addEventListener('click', () => loadPickerDir(c.path));
      wrap.appendChild(btn);
    });
  }

  function updatePickerFooter() {
    const roleDef = ROLES[state.picker.role];
    const p = state.picker;
    const sum = el('pickerSummary');
    const btn = el('pickerConfirmBtn');

    if (p.selectedPath && p.selectedLabel) {
      sum.textContent = 'Selected: ' + p.selectedLabel + SEP + roleDef.label;
      btn.textContent = 'Use Selection';
      btn.disabled = false;
      return;
    }

    const fontCount = p.files.length;
    if (fontCount > 0) {
      const kind = isStaticPath(p.dir) ? ' static' : '';
      sum.textContent = baseName(p.dir) + SEP + fontCount + kind + (fontCount === 1 ? ' file' : ' files');
      btn.textContent = 'Use This Folder';
      btn.disabled = false;
    } else {
      sum.textContent = 'Browse or select a font';
      btn.textContent = 'Use This Folder';
      btn.disabled = true;
    }
  }

  async function loadPickerDir(dirPath) {
    state.picker.dir = dirPath;
    state.picker.expandedZip = null;
    el('pickerPath').textContent = dirPath;
    el('pickerUpBtn').disabled = dirPath === '/sdcard' || dirPath === '/';
    renderPickerRoots();

    const listEl = el('pickerList');
    listEl.innerHTML = '<div class="picker-empty">Scanning...</div>';

    const cmd = 'd=' + shQuote(dirPath) + '; ' +
      'if [ ! -d "$d" ]; then exit 0; fi; ' +
      'for f in "$d"/*; do ' +
      '  [ -e "$f" ] || continue; ' +
      '  name="${f##*/}"; ' +
      '  if [ -d "$f" ]; then ' +
      '    cnt=$(find "$f" -maxdepth 2 -type f \\( -iname "*.ttf" -o -iname "*.otf" -o -iname "*.ttc" -o -iname "*.zip" \\) 2>/dev/null | wc -l); ' +
      '    printf "D|%s|%s\\n" "$name" "$cnt"; ' +
      '  elif [ -f "$f" ]; then ' +
      '    case "$name" in ' +
      '      *.ttf|*.TTF|*.otf|*.OTF|*.ttc|*.TTC|*.zip|*.ZIP) ' +
      '        sz=$(stat -c %s "$f" 2>/dev/null || wc -c < "$f" 2>/dev/null || echo 0); ' +
      '        printf "F|%s|%s\\n" "$name" "$sz"; ' +
      '        ;; ' +
      '    esac; ' +
      '  fi; ' +
      'done';

    const res = await execRoot(cmd);
    const dirs = [];
    const files = [];
    res.stdout.split(/\r?\n/).forEach((line) => {
      if (!line.trim()) return;
      const parts = line.split('|');
      if (parts.length < 3) return;
      const type = parts[0];
      const name = parts[1];
      const num = parseInt(parts[2], 10) || 0;
      if (type === 'D') dirs.push({ name, count: num });
      else files.push({ name, size: num, meta: null });
    });

    dirs.sort((a, b) => {
      if (a.name.toLowerCase() === 'static') return -1;
      if (b.name.toLowerCase() === 'static') return 1;
      return a.name.localeCompare(b.name);
    });
    files.sort((a, b) => a.name.localeCompare(b.name));

    state.picker.dirs = dirs;
    state.picker.files = files;
    renderPickerList();
    updatePickerFooter();

    // Auto-inspect currently active ZIP if visible in this folder.
    const activePath = state.fonts[state.picker.role].path;
    const matchZip = files.find(
      (f) => f.name.toLowerCase().endsWith('.zip') && (dirPath.replace(/\/+$/, '') + '/' + f.name) === activePath
    );
    if (matchZip) {
      const fullPath = dirPath.replace(/\/+$/, '') + '/' + matchZip.name;
      const fonts = await inspectPath(fullPath);
      if (fonts && state.picker.dir === dirPath) {
        matchZip.meta = summarizeForRole(fonts, state.picker.role);
        state.picker.expandedZip = fullPath;
        renderPickerList();
      }
    }
  }

  function renderPickerList() {
    const p = state.picker;
    const roleDef = ROLES[p.role];
    const q = p.query.trim().toLowerCase();
    const listEl = el('pickerList');
    listEl.innerHTML = '';

    const dirs = q ? p.dirs.filter((d) => d.name.toLowerCase().includes(q)) : p.dirs;
    const files = q ? p.files.filter((f) => f.name.toLowerCase().includes(q)) : p.files;

    if (dirs.length === 0 && files.length === 0) {
      listEl.innerHTML = '<div class="picker-empty">' +
        (q ? 'No matches in this folder.' : ('Drop .zip, .ttf, .otf, or .ttc files into ' + p.dir + '.')) +
        '</div>';
      return;
    }

    dirs.forEach((d) => {
      const isStaticDir = d.name.toLowerCase() === 'static';
      const dirFull = p.dir.replace(/\/+$/, '') + '/' + d.name;
      const isActiveDir = state.fonts[p.role].path === dirFull && state.fonts[p.role].hasFonts;
      const card = document.createElement('div');
      card.className = 'picker-card' + (isActiveDir ? ' selected' : '');
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'picker-item';

      const pill = document.createElement('span');
      pill.className = 'ext-pill' + (isActiveDir ? ' accent' : '');
      pill.innerHTML = '<svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 20h16a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.93a2 2 0 0 1-1.66-.9l-.82-1.2A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13c0 1.1.9 2 2 2Z"/></svg>';

      const copy = document.createElement('div');
      copy.className = 'row-copy';
      const title = document.createElement('div');
      title.className = 'row-title';
      title.textContent = d.name;
      const sub = document.createElement('div');
      sub.className = 'row-sub';
      sub.textContent = isStaticDir
        ? (roleDef.label + '/Static' + SEP + 'Static font folder')
        : (d.count + (d.count === 1 ? ' font file' : ' font files'));
      copy.appendChild(title);
      copy.appendChild(sub);

      btn.appendChild(pill);
      btn.appendChild(copy);
      if (isActiveDir) {
        const ab = document.createElement('span');
        ab.className = 'type-pill active';
        ab.textContent = 'Active';
        btn.appendChild(ab);
      } else if (d.count > 0) {
        const badge = document.createElement('span');
        badge.className = 'type-pill';
        badge.textContent = d.count + ' files';
        btn.appendChild(badge);
      }
      const chev = document.createElement('span');
      chev.className = 'chev';
      chev.innerHTML = '<svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m9 18 6-6-6-6"/></svg>';
      btn.appendChild(chev);

      btn.addEventListener('click', () => {
        loadPickerDir(p.dir.replace(/\/+$/, '') + '/' + d.name);
      });
      card.appendChild(btn);
      listEl.appendChild(card);
    });

    files.forEach((f) => {
      const fullPath = p.dir.replace(/\/+$/, '') + '/' + f.name;
      const dot = f.name.lastIndexOf('.');
      const ext = dot >= 0 ? f.name.slice(dot + 1).toUpperCase() : 'FILE';
      const isZip = ext === 'ZIP';
      const isActive = state.fonts[p.role].path === fullPath && state.fonts[p.role].hasFonts;
      const isExpanded = isZip && p.expandedZip === fullPath;
      const isSelected = p.selectedPath === fullPath;

      const card = document.createElement('div');
      card.className = 'picker-card' + (isExpanded || isSelected ? ' selected' : '');

      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'picker-item';

      const pill = document.createElement('span');
      pill.className = 'ext-pill' + (isZip || (f.meta && f.meta.vfOption) ? ' accent' : '');
      pill.textContent = isZip ? 'ZIP' : ((f.meta && f.meta.vfOption) ? 'VF' : ext);

      const copy = document.createElement('div');
      copy.className = 'row-copy';
      const title = document.createElement('div');
      title.className = 'row-title';
      title.textContent = f.name;
      const sub = document.createElement('div');
      sub.className = 'row-sub';

      if (f.meta) {
        if (isZip) {
          const famParts = [];
          if (f.meta.roles.length > 0) famParts.push(f.meta.roles.length + (f.meta.roles.length === 1 ? ' family' : ' families'), ...f.meta.roles);
          else famParts.push(formatBytes(f.size));
          sub.textContent = famParts.join(SEP);
        } else {
          const chosen = f.meta.vfOption || f.meta.staticOption;
          sub.textContent = chosen ? chosen.detail : formatBytes(f.size);
        }
      } else {
        sub.textContent = formatBytes(f.size) + (isZip ? (SEP + 'Tap to inspect') : '');
      }
      copy.appendChild(title);
      copy.appendChild(sub);

      btn.appendChild(pill);
      btn.appendChild(copy);

      if (isActive) {
        const ab = document.createElement('span');
        ab.className = 'type-pill active';
        ab.textContent = 'Active';
        btn.appendChild(ab);
      }

      if (isZip) {
        const chev = document.createElement('span');
        chev.className = 'chev';
        chev.innerHTML = isExpanded
          ? '<svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m18 15-6-6-6 6"/></svg>'
          : '<svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m6 9 6 6 6-6"/></svg>';
        btn.appendChild(chev);
      }

      btn.addEventListener('click', async () => {
        if (isZip) {
          if (p.expandedZip === fullPath) {
            p.expandedZip = null;
            renderPickerList();
            return;
          }
          p.expandedZip = fullPath;
          if (!f.meta) {
            sub.textContent = 'Inspecting ZIP...';
            const fonts = await inspectPath(fullPath);
            f.meta = summarizeForRole(fonts, p.role);
          }
          if (f.meta) {
            p.selectedPath = fullPath;
            if (f.meta.vfOption) {
              p.selectedPreferStatic = false;
              p.selectedLabel = f.meta.vfOption.family + ' (VF)';
            } else if (f.meta.staticOption) {
              p.selectedPreferStatic = true;
              p.selectedLabel = f.meta.staticOption.family + ' (Static)';
            } else {
              p.selectedPreferStatic = false;
              p.selectedLabel = f.name;
            }
          }
          renderPickerList();
          updatePickerFooter();
          return;
        }

        if (!f.meta) {
          const fonts = await inspectPath(fullPath);
          f.meta = summarizeForRole(fonts, p.role);
        }
        p.selectedPath = fullPath;
        p.selectedPreferStatic = !(f.meta && f.meta.vfOption);
        const chosen = f.meta ? (f.meta.vfOption || f.meta.staticOption) : null;
        p.selectedLabel = chosen ? (chosen.family + ' (' + chosen.badge + ')') : f.name;
        renderPickerList();
        updatePickerFooter();
      });

      card.appendChild(btn);

      if (isExpanded && f.meta) {
        const panel = document.createElement('div');
        panel.className = 'zip-panel';
        const lbl = document.createElement('div');
        lbl.className = 'zip-panel-label';
        lbl.textContent = 'Detected for ' + roleDef.label;
        panel.appendChild(lbl);

        const makeRadio = (titleText, detailText, wantStatic, activeOpt, labelText) => {
          const opt = document.createElement('button');
          opt.type = 'button';
          opt.className = 'radio-opt' + (activeOpt ? ' active' : '');
          opt.innerHTML = '<span class="radio-ring"></span><div class="row-copy"><div class="row-title"></div><div class="row-sub"></div></div>';
          opt.querySelector('.row-title').textContent = titleText;
          opt.querySelector('.row-sub').textContent = detailText;
          opt.addEventListener('click', () => {
            p.selectedPath = fullPath;
            p.selectedPreferStatic = wantStatic;
            p.selectedLabel = labelText;
            renderPickerList();
            updatePickerFooter();
          });
          return opt;
        };

        if (f.meta.vfOption) {
          panel.appendChild(makeRadio(
            'Variable (Recommended)',
            f.meta.vfOption.detail,
            false,
            isSelected && !p.selectedPreferStatic,
            f.meta.vfOption.family + ' (VF)'
          ));
        }
        if (f.meta.staticOption) {
          panel.appendChild(makeRadio(
            'Static',
            f.meta.staticOption.detail,
            true,
            isSelected && p.selectedPreferStatic,
            f.meta.staticOption.family + ' (Static)'
          ));
        }
        if (!f.meta.vfOption && !f.meta.staticOption) {
          const empty = document.createElement('div');
          empty.className = 'row-sub';
          empty.textContent = 'No supported font files detected in this archive.';
          panel.appendChild(empty);
        }
        card.appendChild(panel);
      }

      listEl.appendChild(card);
    });
  }

  async function openBackups() {
    el('backupModal').classList.remove('hidden');
    const listEl = el('backupList');
    listEl.innerHTML = '<div class="picker-empty">Loading...</div>';
    const cmd = 'd=' + shQuote(MOJI_BACKUP) + '; [ -d "$d" ] || exit 0; ' +
      'for f in "$d"/*.toml "$d"/*.TOML; do [ -f "$f" ] || continue; ' +
      'sz=$(stat -c %s "$f" 2>/dev/null || echo 0); printf "%s|%s\\n" "${f##*/}" "$sz"; done';
    const res = await execRoot(cmd);
    const items = res.stdout.split(/\r?\n/)
      .filter((l) => l.trim())
      .map((l) => {
        const [name, sz] = l.split('|');
        return { name, size: parseInt(sz, 10) || 0 };
      })
      .sort((a, b) => b.name.localeCompare(a.name));

    listEl.innerHTML = '';
    if (items.length === 0) {
      listEl.innerHTML = '<div class="picker-empty">No backups saved yet.</div>';
      return;
    }

    items.forEach((item) => {
      const fullPath = MOJI_BACKUP + '/' + item.name;
      const card = document.createElement('div');
      card.className = 'picker-card';
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'picker-item';
      btn.innerHTML = '<span class="ext-pill accent">CFG</span><div class="row-copy"><div class="row-title"></div><div class="row-sub"></div></div>';
      btn.querySelector('.row-title').textContent = item.name;
      btn.querySelector('.row-sub').textContent = formatBytes(item.size);
      btn.addEventListener('click', async () => {
        const readRes = await execRoot('cat ' + shQuote(fullPath) + ' 2>/dev/null');
        if (readRes.errno === 0 && readRes.stdout.trim()) {
          parseConfigToml(readRes.stdout);
          el('backupModal').classList.add('hidden');
          await scanAllRoles();
          showToast('Loaded ' + item.name);
        } else {
          showToast('Could not read backup');
        }
      });
      card.appendChild(btn);
      listEl.appendChild(card);
    });
  }

  async function loadAll() {
    await ensureMojiFolders();
    const [docRes, gmsRes, cfgRes, loaderRes] = await Promise.all([
      execRoot(BIN + ' --json doctor'),
      execRoot(BIN + ' --json gms status'),
      execRoot('cat ' + CONFIG_PATH + ' 2>/dev/null'),
      execRoot('cat ' + LOADER_CONF + ' 2>/dev/null')
    ]);

    const doc = extractJson(docRes.stdout);
    if (doc) {
      const env = doc.environment || {};
      const wd = doc.watchdog || {};
      state.romFamily = env.rom_family || 'generic_aosp';
      state.isOneUi = state.romFamily === 'one_ui';
      state.rootManager = env.root_manager || 'Unknown';
      state.metamoduleName = env.metamodule_name || '';
      const needsMeta = state.rootManager === 'kernel_su' || state.rootManager === 'a_patch';
      state.metamoduleOk = !needsMeta || Boolean(env.metamodule_present);
      state.watchdogTripped = Boolean(wd.tripped);
      state.watchdogReason = wd.tripped_reason || '';
      state.watchdogEnabled = wd.enabled !== false;

      const rootLabel = formatRootLabel(state.rootManager) || 'Root';
      const meta = state.metamoduleName ? (' (' + state.metamoduleName + ')') : '';
      el('footInfo').textContent = 'Moji' + SEP + rootLabel + meta;
    }

    const gms = extractJson(gmsRes.stdout);
    if (gms) {
      state.gmsEnabled = Boolean(gms.enabled);
    }

    if (cfgRes.stdout.trim()) parseConfigToml(cfgRes.stdout);
    if (loaderRes.stdout.trim()) parseLoaderConf(loaderRes.stdout);

    await scanAllRoles();
  }

  function bindEvents() {
    el('refreshBtn').addEventListener('click', () => {
      inspectCache.clear();
      loadAll().then(() => showToast('Refreshed'));
    });

    document.querySelectorAll('.font-main').forEach((btn) => {
      btn.addEventListener('click', () => openPicker(btn.dataset.role));
    });

    document.querySelectorAll('.font-clear').forEach((btn) => {
      btn.addEventListener('click', () => {
        const key = btn.dataset.clear;
        state.fonts[key].path = '';
        state.fonts[key].preferStatic = false;
        state.fonts[key].hasFonts = false;
        state.fonts[key].active = false;
        state.fonts[key].badge = 'Stock';
        state.fonts[key].sub = 'Stock system font';
        state.appliedPendingReboot = false;
        render();
        showToast(ROLES[key].label + ' set to stock');
      });
    });

    el('pickerCloseBtn').addEventListener('click', closePicker);
    el('pickerBackdrop').addEventListener('click', closePicker);
    el('pickerUpBtn').addEventListener('click', () => loadPickerDir(parentDir(state.picker.dir)));
    el('pickerSearch').addEventListener('input', (e) => {
      state.picker.query = e.target.value || '';
      renderPickerList();
    });
    el('pickerConfirmBtn').addEventListener('click', async () => {
      const p = state.picker;
      const roleKey = p.role;
      if (p.selectedPath) {
        state.fonts[roleKey].path = p.selectedPath;
        state.fonts[roleKey].preferStatic = p.selectedPreferStatic;
      } else {
        state.fonts[roleKey].path = p.dir;
        state.fonts[roleKey].preferStatic = isStaticPath(p.dir);
      }
      state.appliedPendingReboot = false;
      closePicker();
      await scanRole(roleKey);
      render();
      showToast(ROLES[roleKey].label + ' updated');
    });

    el('weightPresets').addEventListener('click', (e) => {
      const btn = e.target.closest('.seg-btn');
      if (!btn) return;
      state.weight = Number(btn.dataset.weight) || 400;
      state.appliedPendingReboot = false;
      render();
    });

    el('smartOneUiToggle').addEventListener('change', (e) => {
      state.smartOneUiMode = e.target.checked;
      state.appliedPendingReboot = false;
    });
    el('replaceSecNumToggle').addEventListener('change', (e) => {
      state.replaceSecNum = e.target.checked;
      state.appliedPendingReboot = false;
      render();
    });
    el('autoTnumToggle').addEventListener('change', (e) => {
      state.autoTnumSecNum = e.target.checked;
      state.appliedPendingReboot = false;
    });

    el('pixelPresetGroup').addEventListener('click', (e) => {
      const btn = e.target.closest('.seg-btn');
      if (!btn) return;
      state.pixelPreset = btn.dataset.preset;
      state.appliedPendingReboot = false;
      render();
    });
    el('lockscreenClockToggle').addEventListener('change', (e) => {
      state.replaceLockscreenClock = e.target.checked;
      state.appliedPendingReboot = false;
    });

    el('gmsToggle').addEventListener('change', async (e) => {
      const next = e.target.checked;
      const res = await execRoot(BIN + ' --json gms ' + (next ? 'enable' : 'disable'));
      const data = extractJson(res.stdout);
      if (res.errno === 0 && data) {
        state.gmsEnabled = Boolean(data.enabled);
        showToast(state.gmsEnabled ? 'GMS Font Guard on' : 'GMS Font Guard off');
      } else {
        showToast('Could not update GMS guard');
      }
      render();
    });

    el('loaderToggle').addEventListener('change', async (e) => {
      state.loaderEnabled = e.target.checked;
      const res = await writeLoaderConf();
      showToast(res.errno === 0
        ? (state.loaderEnabled ? 'Font Preloader on' : 'Font Preloader off')
        : 'Could not save loader config');
      render();
    });

    el('skipDenyListToggle').addEventListener('change', async (e) => {
      state.skipDenyList = e.target.checked;
      const res = await writeLoaderConf();
      showToast(res.errno === 0
        ? (state.skipDenyList ? 'DenyListed apps skipped' : 'Preloading all apps')
        : 'Could not save loader config');
    });

    el('watchdogToggle').addEventListener('change', async (e) => {
      const next = e.target.checked;
      const res = await execRoot(BIN + ' --json watchdog set --enabled ' + (next ? 'true' : 'false'));
      if (res.errno === 0) {
        state.watchdogEnabled = next;
        showToast(next ? 'Boot Watchdog on' : 'Boot Watchdog off');
      } else {
        showToast('Could not update watchdog');
      }
      render();
    });

    el('clearWatchdogBtn').addEventListener('click', async () => {
      const res = await execRoot(BIN + ' watchdog clear');
      if (res.errno === 0) {
        state.watchdogTripped = false;
        showToast('Watchdog cleared');
        loadAll();
      } else {
        showToast('Could not clear watchdog');
      }
    });

    el('backupsBtn').addEventListener('click', openBackups);
    el('backupCloseBtn').addEventListener('click', () => el('backupModal').classList.add('hidden'));
    el('backupBackdrop').addEventListener('click', () => el('backupModal').classList.add('hidden'));
    el('saveBackupBtn').addEventListener('click', async () => {
      await ensureMojiFolders();
      const now = new Date();
      const pad = (n) => String(n).padStart(2, '0');
      const stamp = now.getFullYear() + pad(now.getMonth() + 1) + pad(now.getDate()) + '-' + pad(now.getHours()) + pad(now.getMinutes());
      const outPath = MOJI_BACKUP + '/moji-' + stamp + '.toml';
      const res = await execRoot('printf %s ' + shQuote(buildConfigToml()) + ' > ' + shQuote(outPath));
      if (res.errno === 0) {
        showToast('Saved backup');
        openBackups();
      } else {
        showToast('Could not save backup');
      }
    });

    el('applyBtn').addEventListener('click', async () => {
      if (state.busy) return;
      state.busy = true;
      render();
      try {
        await scanAllRoles();
        const anyActive = Object.keys(ROLES).some((k) => state.fonts[k].path && state.fonts[k].hasFonts);
        if (!anyActive) {
          showToast('Add fonts to /sdcard/Moji/Sans, Serif, or Mono');
          return;
        }
        const toml = buildConfigToml();
        const saveCmd = 'mkdir -p ' + STATE_DIR + ' && chmod 0700 ' + STATE_DIR +
          ' && printf %s ' + shQuote(toml) + ' > ' + CONFIG_PATH +
          ' && chmod 0600 ' + CONFIG_PATH;
        const saveRes = await execRoot(saveCmd);
        if (saveRes.errno !== 0) {
          showToast('Could not save config');
          return;
        }
        await writeLoaderConf();
        const applyRes = await execRoot(BIN + ' --json apply --config ' + CONFIG_PATH);
        const summary = extractJson(applyRes.stdout);
        if (applyRes.errno === 0 && summary) {
          state.appliedCount = (summary.deployed_fonts || []).length;
          state.appliedPendingReboot = true;
          showToast('Applied ' + state.appliedCount + ' fonts' + SEP + 'Reboot to finish');
        } else {
          const errLine = (applyRes.stderr || applyRes.stdout || 'Apply failed').split(/\r?\n/).find(Boolean);
          showToast(errLine || 'Apply failed');
        }
      } finally {
        state.busy = false;
        render();
      }
    });

    el('rebootBtn').addEventListener('click', async () => {
      showToast('Rebooting...');
      await execRoot('svc power reboot || reboot');
    });

    el('restoreBtn').addEventListener('click', async () => {
      if (!state.restoreArmed) {
        state.restoreArmed = true;
        el('restoreLabel').textContent = 'Tap Again to Reset';
        clearTimeout(restoreTimer);
        restoreTimer = setTimeout(() => {
          state.restoreArmed = false;
          el('restoreLabel').textContent = 'Reset to Stock';
        }, 3000);
        return;
      }
      state.restoreArmed = false;
      clearTimeout(restoreTimer);
      el('restoreLabel').textContent = 'Reset to Stock';
      const res = await execRoot(BIN + ' restore --clear-watchdog');
      if (res.errno === 0) {
        state.appliedPendingReboot = false;
        showToast('Stock restored' + SEP + 'Reboot to finish');
        loadAll();
      } else {
        showToast('Reset failed');
      }
    });
  }

  bindEvents();
  loadAll();
})();
