(() => {
  'use strict';

  const BIN = '/data/adb/modules/font_engine/bin/font-engine';
  const STATE_DIR = '/data/adb/font_engine';
  const CONFIG_PATH = STATE_DIR + '/config.toml';
  const LOADER_CONF = STATE_DIR + '/loader.conf';
  const MOJI_ROOT = '/sdcard/Moji';
  const MOJI_BACKUP = MOJI_ROOT + '/Backup';

  const SLOTS = {
    sans: { key: 'sans', toml: 'sans_serif', label: 'Sans', defaultDir: MOJI_ROOT + '/Sans' },
    serif: { key: 'serif', toml: 'serif', label: 'Serif', defaultDir: MOJI_ROOT + '/Serif' },
    mono: { key: 'mono', toml: 'monospace', label: 'Mono', defaultDir: MOJI_ROOT + '/Mono' }
  };

  const el = (id) => document.getElementById(id);

  const state = {
    romFamily: 'generic_aosp',
    oneUiVersion: null,
    isOneUi: false,
    watchdogTripped: false,
    watchdogReason: '',
    watchdogEnabled: true,
    gmsEnabled: false,
    loaderEnabled: true,
    slots: {
      sans: { path: SLOTS.sans.defaultDir, hasFonts: false, statusText: 'Scanning...' },
      serif: { path: SLOTS.serif.defaultDir, hasFonts: false, statusText: 'Scanning...' },
      mono: { path: SLOTS.mono.defaultDir, hasFonts: false, statusText: 'Scanning...' }
    },
    explorerTarget: 'sans',
    explorerDir: SLOTS.sans.defaultDir,
    weightBoost: 0,
    lineHeight: 1.0,
    otlFeatures: new Set(['liga', 'calt', 'kern']),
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

  function formatBytes(bytes) {
    const n = Number(bytes) || 0;
    if (n < 1024) return n + ' B';
    if (n < 1024 * 1024) return (n / 1024).toFixed(1) + ' KB';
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

  function isFontFileName(p) {
    return /\.(zip|ttf|otf|ttc)$/i.test(p || '');
  }

  function parseFamilySection(raw, tomlName) {
    const re = new RegExp('\\[families\\.' + tomlName + '\\]([\\s\\S]*?)(?=\\n\\[|$)');
    const m = raw.match(re);
    if (!m) return null;
    const body = m[1];
    const enM = body.match(/^\s*enabled\s*=\s*(true|false)/m);
    const srcM = body.match(/^\s*source\s*=\s*"([^"]*)"/m);
    return {
      enabled: enM ? enM[1] === 'true' : true,
      source: srcM ? srcM[1].trim() : ''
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

    const lh = numMatch('line_height');
    if (lh !== null && !Number.isNaN(lh)) {
      state.lineHeight = Math.min(1.4, Math.max(0.8, Math.round(lh * 20) / 20));
    }
    const wght = numMatch('wght');
    if (wght !== null && !Number.isNaN(wght)) {
      const boost = Math.round((wght - 400) / 25) * 25;
      state.weightBoost = Math.min(200, Math.max(0, boost));
    }
    const otlM = raw.match(/^\s*otl_features\s*=\s*\[([^\]]*)\]/m);
    if (otlM) {
      const tags = (otlM[1].match(/"([^"]+)"/g) || []).map((x) => x.replace(/"/g, ''));
      state.otlFeatures = new Set(tags);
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

    Object.values(SLOTS).forEach((slotDef) => {
      const parsed = parseFamilySection(raw, slotDef.toml);
      if (parsed) {
        if (!parsed.enabled) {
          state.slots[slotDef.key].path = '';
        } else if (parsed.source) {
          state.slots[slotDef.key].path = parsed.source;
        }
      }
    });
  }

  function buildConfigToml() {
    const otlList = Array.from(state.otlFeatures)
      .sort()
      .map((t) => '"' + t + '"')
      .join(', ');
    const lines = [
      'schema_version = 1',
      'profile_name = "Moji WebUI"',
      '',
      '[processing]',
      'line_height = ' + state.lineHeight.toFixed(2),
      'otl_features = [' + otlList + ']',
      'normalize_vf_defaults = true',
      'bold_text = ' + (state.weightBoost >= 100 ? 'true' : 'false'),
      'ttc_spoof = false'
    ];
    if (state.weightBoost > 0) {
      lines.push('', '[processing.vf_default_axes]', 'wght = ' + (400 + state.weightBoost).toFixed(2));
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

    Object.values(SLOTS).forEach((slotDef) => {
      const slot = state.slots[slotDef.key];
      const active = Boolean(slot.path && slot.hasFonts);
      lines.push('[families.' + slotDef.toml + ']');
      lines.push('enabled = ' + (active ? 'true' : 'false'));
      if (active) {
        lines.push('source = "' + slot.path.replace(/"/g, '\\"') + '"');
      }
      lines.push('');
    });

    return lines.join('\n');
  }

  function parseLoaderConf(raw) {
    state.loaderEnabled = true;
    raw.split(/\r?\n/).forEach((line) => {
      const t = line.trim();
      if (t.startsWith('enabled=')) {
        const v = t.slice(8).trim();
        state.loaderEnabled = v !== '0' && v !== 'false';
      }
    });
  }

  async function writeLoaderConf() {
    const payload = 'enabled=' + (state.loaderEnabled ? '1' : '0') + '\nmode=all\n';
    const cmd = 'mkdir -p ' + STATE_DIR + ' && chmod 0700 ' + STATE_DIR +
      ' && printf %s ' + shQuote(payload) + ' > ' + LOADER_CONF +
      ' && chmod 0600 ' + LOADER_CONF;
    return execRoot(cmd);
  }

  async function ensureMojiFolders() {
    await execRoot(
      'mkdir -p ' +
      shQuote(SLOTS.sans.defaultDir) + ' ' +
      shQuote(SLOTS.serif.defaultDir) + ' ' +
      shQuote(SLOTS.mono.defaultDir) + ' ' +
      shQuote(MOJI_BACKUP) + ' 2>/dev/null || true'
    );
  }

  async function scanSlot(slotKey) {
    const slot = state.slots[slotKey];
    const path = (slot.path || '').trim();
    if (!path) {
      slot.hasFonts = false;
      slot.statusText = 'Stock';
      return;
    }
    const cmd = 'p=' + shQuote(path) +
      '; if [ -f "$p" ]; then echo FILE; elif [ -d "$p" ]; then ' +
      'find "$p" -maxdepth 2 -type f \\( -iname "*.ttf" -o -iname "*.otf" -o -iname "*.ttc" -o -iname "*.zip" \\) 2>/dev/null | wc -l; ' +
      'else echo MISSING; fi';
    const res = await execRoot(cmd);
    if (res.errno === 127) {
      slot.hasFonts = false;
      slot.statusText = 'Stock';
      return;
    }
    const out = res.stdout.trim();
    if (out === 'FILE') {
      slot.hasFonts = true;
      slot.statusText = 'Selected';
    } else if (out === 'MISSING') {
      slot.hasFonts = false;
      slot.statusText = 'Stock';
    } else {
      const n = parseInt(out, 10) || 0;
      slot.hasFonts = n > 0;
      slot.statusText = n === 0 ? 'Stock' : (n === 1 ? '1 file' : n + ' files');
    }
  }

  async function scanAllSlots() {
    await Promise.all([scanSlot('sans'), scanSlot('serif'), scanSlot('mono')]);
    render();
  }

  async function openExplorer(target, startDir) {
    state.explorerTarget = target;
    const isBackup = target === 'backup';
    el('explorerTitle').textContent = isBackup
      ? 'Restore Backup'
      : 'Pick ' + SLOTS[target].label + ' Font';
    el('useCurrentDirBtn').classList.toggle('hidden', isBackup);
    const dir = startDir || (isBackup ? MOJI_BACKUP : SLOTS[target].defaultDir);
    el('explorerModal').classList.remove('hidden');
    await loadExplorerDir(dir);
  }

  function closeExplorer() {
    el('explorerModal').classList.add('hidden');
  }

  async function loadExplorerDir(dirPath) {
    state.explorerDir = dirPath;
    el('explorerPath').textContent = dirPath;
    el('explorerUpBtn').disabled = dirPath === '/sdcard' || dirPath === '/';

    el('explorerRoots').querySelectorAll('.chip').forEach((chip) => {
      chip.classList.toggle('active', chip.dataset.root === dirPath);
    });

    const listEl = el('explorerList');
    listEl.innerHTML = '<div class="explorer-empty">Loading...</div>';

    const cmd = 'd=' + shQuote(dirPath) + '; ' +
      'if [ ! -d "$d" ]; then exit 0; fi; ' +
      'for f in "$d"/*; do ' +
      '  [ -e "$f" ] || continue; ' +
      '  name="${f##*/}"; ' +
      '  if [ -d "$f" ]; then printf "D|%s|0\\n" "$name"; ' +
      '  elif [ -f "$f" ]; then ' +
      '    case "$name" in ' +
      '      *.ttf|*.TTF|*.otf|*.OTF|*.ttc|*.TTC|*.zip|*.ZIP|*.toml|*.TOML) ' +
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
      const size = parseInt(parts[2], 10) || 0;
      if (type === 'D') dirs.push({ name });
      else files.push({ name, size });
    });

    dirs.sort((a, b) => a.name.localeCompare(b.name));
    files.sort((a, b) => a.name.localeCompare(b.name));

    listEl.innerHTML = '';
    if (dirs.length === 0 && files.length === 0) {
      const hint = dirPath === MOJI_BACKUP
        ? 'No saved backups yet. Tap Save Backup on the main screen.'
        : 'Drop .zip, .ttf, .otf, or .ttc font files into ' + dirPath + '.';
      listEl.innerHTML = '<div class="explorer-empty">' + hint + '</div>';
      return;
    }

    dirs.forEach((d) => {
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'explorer-item';
      btn.innerHTML =
        '<span class="ext-pill dir">DIR</span>' +
        '<div class="row-copy"><div class="row-title"></div><div class="row-sub">Folder</div></div>' +
        '<svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" class="chev"><path d="m9 18 6-6-6-6"/></svg>';
      btn.querySelector('.row-title').textContent = d.name;
      btn.addEventListener('click', () => {
        loadExplorerDir(dirPath.replace(/\/+$/, '') + '/' + d.name);
      });
      listEl.appendChild(btn);
    });

    files.forEach((f) => {
      const dot = f.name.lastIndexOf('.');
      const ext = dot >= 0 ? f.name.slice(dot + 1).toUpperCase() : 'FILE';
      const fullPath = dirPath.replace(/\/+$/, '') + '/' + f.name;
      const isBackupToml = ext === 'TOML';

      if (state.explorerTarget === 'backup' && !isBackupToml) return;
      if (state.explorerTarget !== 'backup' && isBackupToml) return;

      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'explorer-item';
      btn.innerHTML =
        '<span class="ext-pill"></span>' +
        '<div class="row-copy"><div class="row-title"></div><div class="row-sub"></div></div>';
      btn.querySelector('.ext-pill').textContent = ext;
      btn.querySelector('.row-title').textContent = f.name;
      btn.querySelector('.row-sub').textContent = (isBackupToml ? 'Backup config - ' : '') + formatBytes(f.size);

      btn.addEventListener('click', async () => {
        if (isBackupToml) {
          const readRes = await execRoot('cat ' + shQuote(fullPath) + ' 2>/dev/null');
          if (readRes.errno === 0 && readRes.stdout.trim()) {
            parseConfigToml(readRes.stdout);
            closeExplorer();
            await scanAllSlots();
            showToast('Loaded backup ' + f.name);
          } else {
            showToast('Could not read backup');
          }
          return;
        }
        const target = state.explorerTarget;
        state.slots[target].path = fullPath;
        closeExplorer();
        await scanSlot(target);
        render();
        showToast(SLOTS[target].label + ': ' + f.name);
      });
      listEl.appendChild(btn);
    });
  }

  function render() {
    el('statusSummary').textContent = formatRomLabel(state.romFamily);

    el('watchdogBanner').classList.toggle('hidden', !state.watchdogTripped);
    if (state.watchdogReason) {
      el('watchdogReason').textContent = state.watchdogReason;
    }

    Object.values(SLOTS).forEach((slotDef) => {
      const slot = state.slots[slotDef.key];
      const badgeEl = el(slotDef.key + 'Badge');
      const subEl = el(slotDef.key + 'Sub');
      const clearEl = el(slotDef.key + 'Clear');
      badgeEl.textContent = slot.statusText;
      if (!slot.path) {
        subEl.textContent = 'Stock system font';
      } else if (isFontFileName(slot.path)) {
        subEl.textContent = baseName(slot.path);
      } else {
        subEl.textContent = slot.path;
      }
      clearEl.classList.toggle('hidden', !slot.hasFonts);
    });

    el('weightValue').textContent = '+' + state.weightBoost;
    el('weightSlider').value = String(state.weightBoost);
    el('weightPresets').querySelectorAll('.seg-btn').forEach((b) => {
      b.classList.toggle('active', Number(b.dataset.weight) === state.weightBoost);
    });

    el('lineHeightValue').textContent = state.lineHeight.toFixed(2) + 'x';
    el('lineHeightSlider').value = state.lineHeight.toFixed(2);

    el('otlChips').querySelectorAll('.chip').forEach((c) => {
      c.classList.toggle('active', state.otlFeatures.has(c.dataset.otl));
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
    el('watchdogToggle').checked = state.watchdogEnabled;

    el('applyBtn').disabled = state.busy;
    el('applyBtn').textContent = state.busy ? 'Applying...' : 'Apply Fonts';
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
      state.oneUiVersion = env.oneui_version || null;
      state.isOneUi = state.romFamily === 'one_ui';
      state.watchdogTripped = Boolean(wd.tripped);
      state.watchdogReason = wd.tripped_reason || '';
      state.watchdogEnabled = wd.enabled !== false;

      const mgr = env.root_manager || 'Root';
      const meta = env.metamodule_name ? ' (' + env.metamodule_name + ')' : '';
      el('footInfo').textContent = 'Moji Android Font Changer - ' + mgr + meta;
    }

    const gms = extractJson(gmsRes.stdout);
    if (gms) {
      state.gmsEnabled = Boolean(gms.enabled);
    }

    if (cfgRes.stdout.trim()) {
      parseConfigToml(cfgRes.stdout);
    }
    if (loaderRes.stdout.trim()) {
      parseLoaderConf(loaderRes.stdout);
    }

    await scanAllSlots();
  }

  function bindEvents() {
    el('refreshBtn').addEventListener('click', () => {
      loadAll().then(() => showToast('Refreshed'));
    });

    document.querySelectorAll('.slot-main').forEach((btn) => {
      btn.addEventListener('click', () => {
        const key = btn.dataset.slot;
        const cur = state.slots[key].path;
        const start = !cur
          ? SLOTS[key].defaultDir
          : (isFontFileName(cur) ? parentDir(cur) : cur);
        openExplorer(key, start);
      });
    });

    document.querySelectorAll('.slot-clear').forEach((btn) => {
      btn.addEventListener('click', () => {
        const key = btn.dataset.clear;
        state.slots[key].path = '';
        state.slots[key].hasFonts = false;
        state.slots[key].statusText = 'Stock';
        render();
        showToast(SLOTS[key].label + ' set to Stock');
      });
    });

    el('openBackupBtn').addEventListener('click', () => openExplorer('backup', MOJI_BACKUP));
    el('explorerCloseBtn').addEventListener('click', closeExplorer);
    el('explorerBackdrop').addEventListener('click', closeExplorer);
    el('explorerUpBtn').addEventListener('click', () => {
      loadExplorerDir(parentDir(state.explorerDir));
    });
    el('explorerRoots').addEventListener('click', (e) => {
      const chip = e.target.closest('.chip');
      if (!chip) return;
      loadExplorerDir(chip.dataset.root);
    });
    el('useCurrentDirBtn').addEventListener('click', async () => {
      const target = state.explorerTarget;
      if (!SLOTS[target]) return;
      state.slots[target].path = state.explorerDir;
      closeExplorer();
      await scanSlot(target);
      render();
      showToast(SLOTS[target].label + ': ' + baseName(state.explorerDir));
    });

    el('weightPresets').addEventListener('click', (e) => {
      const btn = e.target.closest('.seg-btn');
      if (!btn) return;
      state.weightBoost = Number(btn.dataset.weight) || 0;
      render();
    });

    el('weightSlider').addEventListener('input', (e) => {
      state.weightBoost = Number(e.target.value) || 0;
      render();
    });

    el('lineHeightSlider').addEventListener('input', (e) => {
      state.lineHeight = parseFloat(e.target.value) || 1.0;
      render();
    });

    el('otlChips').addEventListener('click', (e) => {
      const chip = e.target.closest('.chip');
      if (!chip) return;
      const tag = chip.dataset.otl;
      if (state.otlFeatures.has(tag)) state.otlFeatures.delete(tag);
      else state.otlFeatures.add(tag);
      render();
    });

    el('smartOneUiToggle').addEventListener('change', (e) => {
      state.smartOneUiMode = e.target.checked;
    });
    el('replaceSecNumToggle').addEventListener('change', (e) => {
      state.replaceSecNum = e.target.checked;
      render();
    });
    el('autoTnumToggle').addEventListener('change', (e) => {
      state.autoTnumSecNum = e.target.checked;
    });

    el('pixelPresetGroup').addEventListener('click', (e) => {
      const btn = e.target.closest('.seg-btn');
      if (!btn) return;
      state.pixelPreset = btn.dataset.preset;
      render();
    });
    el('lockscreenClockToggle').addEventListener('change', (e) => {
      state.replaceLockscreenClock = e.target.checked;
    });

    el('gmsToggle').addEventListener('change', async (e) => {
      const next = e.target.checked;
      const res = await execRoot(BIN + ' --json gms ' + (next ? 'enable' : 'disable'));
      const data = extractJson(res.stdout);
      if (res.errno === 0 && data) {
        state.gmsEnabled = Boolean(data.enabled);
        showToast(state.gmsEnabled ? 'GMS fonts blocked' : 'GMS fonts restored');
      } else {
        showToast('Could not update GMS guard');
      }
      render();
    });

    el('loaderToggle').addEventListener('change', async (e) => {
      state.loaderEnabled = e.target.checked;
      const res = await writeLoaderConf();
      showToast(res.errno === 0
        ? (state.loaderEnabled ? 'Zygisk loader enabled' : 'Zygisk loader disabled')
        : 'Could not save loader config');
    });

    el('saveBackupBtn').addEventListener('click', async () => {
      await ensureMojiFolders();
      const now = new Date();
      const pad = (n) => String(n).padStart(2, '0');
      const stamp = now.getFullYear() + pad(now.getMonth() + 1) + pad(now.getDate()) + '-' + pad(now.getHours()) + pad(now.getMinutes());
      const outPath = MOJI_BACKUP + '/moji-' + stamp + '.toml';
      const toml = buildConfigToml();
      const res = await execRoot('printf %s ' + shQuote(toml) + ' > ' + shQuote(outPath));
      showToast(res.errno === 0 ? 'Saved to Moji/Backup' : 'Could not save backup');
    });

    el('watchdogToggle').addEventListener('change', async (e) => {
      const next = e.target.checked;
      const res = await execRoot(BIN + ' --json watchdog set --enabled ' + (next ? 'true' : 'false'));
      if (res.errno === 0) {
        state.watchdogEnabled = next;
        showToast(next ? 'Watchdog enabled' : 'Watchdog disabled');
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

    el('applyBtn').addEventListener('click', async () => {
      if (state.busy) return;
      state.busy = true;
      render();
      try {
        await scanAllSlots();
        const anyActive = Object.keys(SLOTS).some((k) => state.slots[k].path && state.slots[k].hasFonts);
        if (!anyActive) {
          showToast('Add fonts to /sdcard/Moji/Sans, Serif, or Mono first');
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
          const count = (summary.deployed_fonts || []).length;
          showToast('Applied ' + count + ' fonts - reboot to finish');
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
      showToast(res.errno === 0 ? 'Stock fonts restored - reboot to finish' : 'Reset failed');
      loadAll();
    });
  }

  bindEvents();
  loadAll();
})();
