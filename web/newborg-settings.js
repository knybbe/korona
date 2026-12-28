/**
 * Newborg Game UI — Shared Settings Component (v0.1.0)
 * Zero-dependency ES module. Also attaches globalThis.NewborgSettings.
 */

const STORAGE_PREFIX = 'ngl_settings_';
const THEME_STORAGE_KEY = 'yl:theme';
const VALID_THEMES = ['system', 'light', 'dark'];
const THEME_COLORS = {
  light: '#f4f8fc',
  dark: '#0c1829',
};

const KEY_LABELS = {
  ShiftLeft: 'L-Shift',
  ShiftRight: 'R-Shift',
  ControlLeft: 'L-Ctrl',
  ControlRight: 'R-Ctrl',
  AltLeft: 'L-Alt',
  AltRight: 'R-Alt',
  MetaLeft: 'L-Meta',
  MetaRight: 'R-Meta',
  Space: 'Space',
  ArrowLeft: '←',
  ArrowRight: '→',
  ArrowUp: '↑',
  ArrowDown: '↓',
  Escape: 'Esc',
  Enter: 'Enter',
  NumpadEnter: 'Num Enter',
  Tab: 'Tab',
  Backspace: 'Backspace',
  Delete: 'Del',
  Insert: 'Ins',
  Home: 'Home',
  End: 'End',
  PageUp: 'PgUp',
  PageDown: 'PgDn',
  CapsLock: 'Caps',
  NumpadAdd: 'Num +',
  NumpadSubtract: 'Num -',
  NumpadMultiply: 'Num *',
  NumpadDivide: 'Num /',
  NumpadDecimal: 'Num .',
  Slash: '/',
  Backslash: '\\',
  Period: '.',
  Comma: ',',
  Semicolon: ';',
  Quote: "'",
  BracketLeft: '[',
  BracketRight: ']',
  Minus: '-',
  Equal: '=',
  Backquote: '`',
};

/**
 * Format a KeyboardEvent.code value into a concise, human-readable keycap label.
 * @param {string} code
 * @returns {string}
 */
export function formatKeyCode(code) {
  if (!code || typeof code !== 'string') return '—';
  const trimmed = code.trim();
  if (!trimmed) return '—';
  if (Object.hasOwn(KEY_LABELS, trimmed)) {
    return KEY_LABELS[trimmed];
  }
  if (trimmed.length === 4 && trimmed.startsWith('Key')) {
    return trimmed.slice(3).toUpperCase();
  }
  if (trimmed.length === 6 && trimmed.startsWith('Digit')) {
    return trimmed.slice(5);
  }
  if (trimmed.length === 7 && trimmed.startsWith('Numpad')) {
    return 'Num ' + trimmed.slice(6);
  }
  return trimmed;
}

function clampVolume(value, fallback) {
  const num = Number(value);
  if (!Number.isFinite(num)) return fallback;
  if (num < 0) return 0;
  if (num > 1) return 1;
  return Math.round(num * 100) / 100;
}

function getStorage() {
  try {
    if (typeof globalThis !== 'undefined' && globalThis.localStorage) {
      return globalThis.localStorage;
    }
  } catch {
    // Storage access can throw in restricted contexts.
  }
  return null;
}

function readStorage(key) {
  const storage = getStorage();
  if (!storage) return null;
  try {
    return storage.getItem(key);
  } catch {
    return null;
  }
}

function writeStorage(key, value) {
  const storage = getStorage();
  if (!storage) return;
  try {
    storage.setItem(key, value);
  } catch {
    // Ignore quota or privacy-mode storage errors.
  }
}

function readJson(key) {
  const raw = readStorage(key);
  if (!raw) return null;
  try {
    const parsed = JSON.parse(raw);
    return parsed && typeof parsed === 'object' ? parsed : null;
  } catch {
    return null;
  }
}

function normalizeSlots(codes, minLen) {
  const list = Array.isArray(codes) ? codes : [];
  const size = Math.max(minLen, list.length);
  const out = [];
  for (let i = 0; i < size; i += 1) {
    const item = list[i];
    out.push(typeof item === 'string' ? item.trim() : '');
  }
  return out;
}

function systemPrefersDark() {
  try {
    if (typeof globalThis !== 'undefined' && typeof globalThis.matchMedia === 'function') {
      return globalThis.matchMedia('(prefers-color-scheme: dark)').matches;
    }
  } catch {
    // Ignore if matchMedia is unavailable.
  }
  return false;
}

function resolveTheme(theme) {
  if (theme === 'dark') return 'dark';
  if (theme === 'light') return 'light';
  return systemPrefersDark() ? 'dark' : 'light';
}

function applyThemeToDocument(theme) {
  if (typeof document === 'undefined' || !document.documentElement) {
    return resolveTheme(theme);
  }
  const resolved = resolveTheme(theme);
  const root = document.documentElement;
  root.setAttribute('data-theme', resolved);
  root.classList.toggle('dark', resolved === 'dark');
  root.classList.toggle('light', resolved === 'light');

  let colorSchemeMeta = document.querySelector('meta[name="color-scheme"]');
  if (!colorSchemeMeta && document.head) {
    colorSchemeMeta = document.createElement('meta');
    colorSchemeMeta.setAttribute('name', 'color-scheme');
    document.head.appendChild(colorSchemeMeta);
  }
  if (colorSchemeMeta) {
    colorSchemeMeta.setAttribute('content', theme === 'system' ? 'light dark' : theme);
  }

  let themeColorMeta = document.querySelector('meta[name="theme-color"]');
  if (!themeColorMeta && document.head) {
    themeColorMeta = document.createElement('meta');
    themeColorMeta.setAttribute('name', 'theme-color');
    document.head.appendChild(themeColorMeta);
  }
  if (themeColorMeta) {
    themeColorMeta.setAttribute('content', THEME_COLORS[resolved]);
  }
  return resolved;
}

function getSlotLabel(index) {
  if (index === 0) return 'Primary';
  if (index === 1) return 'Alt';
  return 'Alt ' + String(index);
}

function extractCode(eventOrCode) {
  if (typeof eventOrCode === 'string') return eventOrCode.trim();
  if (eventOrCode && typeof eventOrCode === 'object' && typeof eventOrCode.code === 'string') {
    return eventOrCode.code.trim();
  }
  return '';
}

function createEl(tag, className, text) {
  const el = document.createElement(tag);
  if (className) el.className = className;
  if (text !== undefined && text !== null) el.textContent = text;
  return el;
}

let instanceCounter = 0;

/**
 * Create a unified settings controller and modal UI for a Newborg browser game.
 * @param {object} config
 */
export function createGameSettings(config = {}) {
  instanceCounter += 1;
  const uid = 'ngl-s' + String(instanceCounter);
  const gameId = typeof config.gameId === 'string' && config.gameId.trim()
    ? config.gameId.trim()
    : 'default';
  const storageKey = STORAGE_PREFIX + gameId;
  const title = typeof config.title === 'string' ? config.title : 'Settings';
  const subtitle = typeof config.subtitle === 'string' ? config.subtitle : '';

  const actions = Array.isArray(config.actions)
    ? config.actions.filter((a) => a && typeof a.id === 'string' && a.id.trim())
    : [];
  const actionMap = new Map();
  for (const action of actions) {
    actionMap.set(action.id, {
      id: action.id,
      label: typeof action.label === 'string' ? action.label : action.id,
      description: typeof action.description === 'string' ? action.description : '',
      defaultCodes: Array.isArray(action.defaultCodes)
        ? action.defaultCodes.map((c) => (typeof c === 'string' ? c.trim() : ''))
        : [],
    });
  }

  const audioCfg = config.audio && typeof config.audio === 'object' ? config.audio : {};
  const audioEnabled = audioCfg.enabled !== false;
  const defaultMuted = Boolean(audioCfg.defaultMuted);
  const defaultVolume = clampVolume(
    audioCfg.defaultVolume !== undefined ? audioCfg.defaultVolume : 0.8,
    0.8
  );

  const displayCfg = config.display && typeof config.display === 'object' ? config.display : {};
  const themesEnabled = displayCfg.themes !== false;
  const displayOptions = Array.isArray(displayCfg.options)
    ? displayCfg.options.filter((o) => o && typeof o.id === 'string' && o.id.trim())
    : [];

  const hasGameSlot = Boolean(config.gameSlot);
  const hasRulesSlot = Boolean(config.rulesSlot);
  const hasOnlineSlot = Boolean(config.onlineSlot);
  const availableTabs = [];
  if (hasGameSlot) availableTabs.push({ id: 'game', label: 'Game' });
  if (hasOnlineSlot) availableTabs.push({ id: 'online', label: 'Online' });
  if (actions.length > 0) availableTabs.push({ id: 'controls', label: 'Controls' });
  if (audioEnabled) availableTabs.push({ id: 'audio', label: 'Audio' });
  if (themesEnabled || displayOptions.length > 0 || config.displaySlot) {
    availableTabs.push({ id: 'display', label: 'Display' });
  }
  if (hasRulesSlot) availableTabs.push({ id: 'rules', label: 'Rules' });
  if (availableTabs.length === 0) {
    availableTabs.push({ id: 'display', label: 'Display' });
  }

  const validTabIds = new Set(availableTabs.map((t) => t.id));
  const initialTab = typeof config.initialTab === 'string' && validTabIds.has(config.initialTab)
    ? config.initialTab
    : availableTabs[0].id;

  const onChange = typeof config.onChange === 'function' ? config.onChange : null;
  const onOpenChange = typeof config.onOpenChange === 'function' ? config.onOpenChange : null;

  function buildDefaultBindings() {
    const bindings = {};
    for (const action of actionMap.values()) {
      bindings[action.id] = normalizeSlots(action.defaultCodes, 2);
    }
    return bindings;
  }

  function buildDefaultDisplayOptions() {
    const values = {};
    for (const opt of displayOptions) {
      values[opt.id] = opt.type === 'toggle' ? Boolean(opt.defaultValue) : opt.defaultValue;
    }
    return values;
  }

  function loadInitialState() {
    const saved = readJson(storageKey);
    const bindings = buildDefaultBindings();
    if (saved && saved.bindings && typeof saved.bindings === 'object') {
      for (const action of actionMap.values()) {
        const storedSlots = saved.bindings[action.id];
        if (Array.isArray(storedSlots)) {
          const minLen = Math.max(2, action.defaultCodes.length);
          bindings[action.id] = normalizeSlots(storedSlots, minLen);
        }
      }
    }

    const savedAudio = saved && saved.audio && typeof saved.audio === 'object' ? saved.audio : {};
    const audio = {
      muted: typeof savedAudio.muted === 'boolean' ? savedAudio.muted : defaultMuted,
      volume: savedAudio.volume !== undefined
        ? clampVolume(savedAudio.volume, defaultVolume)
        : defaultVolume,
    };

    const sharedTheme = readStorage(THEME_STORAGE_KEY);
    const savedDisplay = saved && saved.display && typeof saved.display === 'object' ? saved.display : {};
    const fallbackTheme = typeof displayCfg.defaultTheme === 'string' && VALID_THEMES.includes(displayCfg.defaultTheme)
      ? displayCfg.defaultTheme
      : 'system';
    let theme = fallbackTheme;
    if (typeof sharedTheme === 'string' && VALID_THEMES.includes(sharedTheme)) {
      theme = sharedTheme;
    } else if (typeof savedDisplay.theme === 'string' && VALID_THEMES.includes(savedDisplay.theme)) {
      theme = savedDisplay.theme;
    }

    const options = buildDefaultDisplayOptions();
    if (savedDisplay.options && typeof savedDisplay.options === 'object') {
      for (const opt of displayOptions) {
        if (Object.hasOwn(savedDisplay.options, opt.id)) {
          const raw = savedDisplay.options[opt.id];
          options[opt.id] = opt.type === 'toggle' ? Boolean(raw) : raw;
        }
      }
    }

    return {
      bindings,
      audio,
      display: {
        theme,
        options,
      },
    };
  }

  const state = loadInitialState();
  let openState = false;
  let activeTab = initialTab;
  let capturing = null; // { actionId, slotIndex }
  let conflictMessage = '';
  let destroyed = false;

  // DOM references when running in a browser environment.
  let dialog = null;
  let sheetEl = null;
  let headerEl = null;
  let tablistEl = null;
  let bodyEl = null;
  let tabButtons = new Map();
  let tabPanels = new Map();
  let controlsListEl = null;
  let noticeEl = null;
  let muteInputEl = null;
  let volumeInputEl = null;
  let volumeValueEl = null;
  let themeButtons = new Map();
  let systemHintEl = null;
  let optionControls = new Map();
  let mediaQuery = null;
  let gameSlotMounted = false;
  let displaySlotMounted = false;
  let rulesSlotMounted = false;
  let onlineSlotMounted = false;
  let pressedOutside = false;

  function persist() {
    const payload = {
      bindings: state.bindings,
      audio: state.audio,
      display: state.display,
    };
    writeStorage(storageKey, JSON.stringify(payload));
  }

  function snapshotState() {
    const bindingsCopy = {};
    for (const [id, slots] of Object.entries(state.bindings)) {
      bindingsCopy[id] = slots.slice();
    }
    return {
      gameId,
      bindings: bindingsCopy,
      audio: {
        enabled: audioEnabled,
        muted: state.audio.muted,
        volume: state.audio.volume,
      },
      display: {
        theme: state.display.theme,
        resolvedTheme: resolveTheme(state.display.theme),
        options: { ...state.display.options },
      },
    };
  }

  function emitChange(change) {
    if (onChange) {
      onChange(snapshotState(), change);
    }
  }

  function setNotice(text) {
    conflictMessage = text || '';
    if (!noticeEl) return;
    noticeEl.textContent = conflictMessage;
    noticeEl.hidden = !conflictMessage;
  }

  function cancelCapture() {
    if (!capturing) return;
    capturing = null;
    renderControls();
  }

  function startCapture(actionId, slotIndex) {
    if (!actionMap.has(actionId)) return;
    if (capturing && capturing.actionId === actionId && capturing.slotIndex === slotIndex) {
      cancelCapture();
      return;
    }
    capturing = { actionId, slotIndex };
    setNotice('');
    renderControls();
  }

  function getActionCodes(actionId) {
    const slots = state.bindings[actionId];
    if (!Array.isArray(slots)) return [];
    return slots.filter((c) => Boolean(c));
  }

  function matchesAction(eventOrCode, actionId) {
    const code = extractCode(eventOrCode);
    if (!code) return false;
    const slots = state.bindings[actionId];
    if (!Array.isArray(slots)) return false;
    return slots.includes(code);
  }

  function getActionForEvent(eventOrCode) {
    const code = extractCode(eventOrCode);
    if (!code) return null;
    for (const action of actionMap.values()) {
      const slots = state.bindings[action.id];
      if (Array.isArray(slots) && slots.includes(code)) {
        return action.id;
      }
    }
    return null;
  }

  function setBinding(actionId, slotIndex, rawCode) {
    if (!actionMap.has(actionId)) return {};
    const index = Number(slotIndex);
    if (!Number.isInteger(index) || index < 0) return {};

    const code = typeof rawCode === 'string' ? rawCode.trim() : '';
    const slots = state.bindings[actionId];
    while (slots.length <= index) {
      slots.push('');
    }

    const prevCode = slots[index];
    if (prevCode === code) {
      return {};
    }

    if (!code) {
      slots[index] = '';
      setNotice('');
      persist();
      renderControls();
      emitChange({ section: 'bindings', actionId, slotIndex: index, code: '' });
      return {};
    }

    // Check for duplicate inside the same action first.
    const sameIdx = slots.indexOf(code);
    if (sameIdx !== -1 && sameIdx !== index) {
      slots[sameIdx] = prevCode;
      slots[index] = code;
      setNotice('Reordered ' + formatKeyCode(code) + ' within ' + actionMap.get(actionId).label + '.');
      persist();
      renderControls();
      emitChange({ section: 'bindings', actionId, slotIndex: index, code });
      return {};
    }

    // Check for conflict with another action and swap cleanly.
    let swappedWith;
    let swapNotice = '';
    for (const other of actionMap.values()) {
      if (other.id === actionId) continue;
      const otherSlots = state.bindings[other.id];
      const conflictIdx = otherSlots.indexOf(code);
      if (conflictIdx !== -1) {
        otherSlots[conflictIdx] = prevCode;
        swappedWith = other.id;
        const movedLabel = formatKeyCode(code);
        if (prevCode) {
          swapNotice = movedLabel + ' swapped with ' + other.label + ' (now ' + formatKeyCode(prevCode) + ').';
        } else {
          swapNotice = movedLabel + ' moved from ' + other.label + '.';
        }
        break;
      }
    }

    slots[index] = code;
    setNotice(swapNotice);
    persist();
    renderControls();

    const change = { section: 'bindings', actionId, slotIndex: index, code };
    if (swappedWith) change.swappedWith = swappedWith;
    emitChange(change);
    return swappedWith ? { swappedWith } : {};
  }

  function resetBindings() {
    capturing = null;
    state.bindings = buildDefaultBindings();
    setNotice('Default controls restored.');
    persist();
    renderControls();
    emitChange({ section: 'bindings', reset: true });
  }

  function setMuted(muted) {
    const next = Boolean(muted);
    state.audio.muted = next;
    persist();
    renderAudio();
    emitChange({ section: 'audio', key: 'muted', value: next });
  }

  function setVolume(vol01) {
    const next = clampVolume(vol01, state.audio.volume);
    state.audio.volume = next;
    persist();
    renderAudio();
    emitChange({ section: 'audio', key: 'volume', value: next });
  }

  function setTheme(theme) {
    const next = VALID_THEMES.includes(theme) ? theme : 'system';
    state.display.theme = next;
    writeStorage(THEME_STORAGE_KEY, next);
    persist();
    applyThemeToDocument(next);
    renderDisplay();
    emitChange({ section: 'display', key: 'theme', value: next });
  }

  function setDisplayOption(id, val) {
    const def = displayOptions.find((o) => o.id === id);
    if (!def) return;
    const next = def.type === 'toggle' ? Boolean(val) : val;
    state.display.options[id] = next;
    persist();
    renderDisplay();
    emitChange({ section: 'display', key: 'option', id, value: next });
  }

  function resetAll() {
    capturing = null;
    state.bindings = buildDefaultBindings();
    state.audio.muted = defaultMuted;
    state.audio.volume = defaultVolume;
    state.display.theme = 'system';
    state.display.options = buildDefaultDisplayOptions();
    writeStorage(THEME_STORAGE_KEY, 'system');
    persist();
    applyThemeToDocument('system');
    setNotice('All settings reset to defaults.');
    renderControls();
    renderAudio();
    renderDisplay();
    emitChange({ section: 'all', reset: true });
  }

  function setTab(tab) {
    if (!validTabIds.has(tab)) return;
    if (capturing && tab !== 'controls') {
      cancelCapture();
    }
    activeTab = tab;
    if (!dialog) return;

    for (const [id, btn] of tabButtons.entries()) {
      const selected = id === activeTab;
      btn.setAttribute('aria-selected', selected ? 'true' : 'false');
      btn.setAttribute('tabindex', selected ? '0' : '-1');
      if (selected) {
        btn.setAttribute('focusgroupstart', '');
        if (typeof btn.scrollIntoView === 'function') {
          try {
            btn.scrollIntoView({ block: 'nearest', inline: 'nearest' });
          } catch {
            // Older browsers ignore options safely.
          }
        }
      } else {
        btn.removeAttribute('focusgroupstart');
      }
    }

    for (const [id, panel] of tabPanels.entries()) {
      const selected = id === activeTab;
      if (selected) {
        panel.removeAttribute('hidden');
        panel.setAttribute('tabindex', '0');
      } else {
        panel.hidden = true;
        panel.removeAttribute('tabindex');
      }
    }
  }

  function renderControls() {
    if (!controlsListEl) return;
    controlsListEl.textContent = '';

    for (const action of actionMap.values()) {
      const row = createEl('div', 'ngl-action-row');
      const info = createEl('div', 'ngl-action-info');
      info.appendChild(createEl('div', 'ngl-action-label', action.label));
      if (action.description) {
        info.appendChild(createEl('div', 'ngl-action-desc', action.description));
      }

      const slotsWrap = createEl('div', 'ngl-slots');
      const slots = state.bindings[action.id] || [];
      for (let i = 0; i < slots.length; i += 1) {
        const code = slots[i];
        const isThisCapturing = Boolean(
          capturing && capturing.actionId === action.id && capturing.slotIndex === i
        );
        const slotLabel = getSlotLabel(i);

        const btn = createEl('button', 'ngl-keycap');
        btn.type = 'button';
        btn.setAttribute('aria-pressed', isThisCapturing ? 'true' : 'false');
        if (isThisCapturing) {
          btn.classList.add('is-capturing');
        } else if (!code) {
          btn.classList.add('is-empty');
        }

        const slotTag = createEl('span', 'ngl-keycap-slot', slotLabel);
        const keyText = isThisCapturing ? 'Press a key…' : formatKeyCode(code);
        const keyLabel = createEl('span', 'ngl-keycap-value', keyText);
        btn.appendChild(slotTag);
        btn.appendChild(keyLabel);

        const ariaName = isThisCapturing
          ? action.label + ' ' + slotLabel + ' key, waiting for key press. Press Escape to cancel.'
          : action.label + ' ' + slotLabel + ' key: ' + (code ? formatKeyCode(code) : 'unbound') + '. Activate to rebind.';
        btn.setAttribute('aria-label', ariaName);

        btn.addEventListener('click', () => startCapture(action.id, i));
        slotsWrap.appendChild(btn);
      }

      row.appendChild(info);
      row.appendChild(slotsWrap);
      controlsListEl.appendChild(row);
    }

    if (noticeEl) {
      noticeEl.textContent = conflictMessage;
      noticeEl.hidden = !conflictMessage;
    }
  }

  function renderAudio() {
    if (muteInputEl) {
      // Toggle reads "Sound effects" ON when not muted.
      muteInputEl.checked = !state.audio.muted;
    }
    const vol100 = Math.round(state.audio.volume * 100);
    if (volumeInputEl) {
      volumeInputEl.value = String(vol100);
      volumeInputEl.disabled = state.audio.muted;
      volumeInputEl.setAttribute('aria-valuetext', String(vol100) + ' of 100');
      volumeInputEl.style.setProperty('--control-value', String(vol100));
      volumeInputEl.style.setProperty('--attr-min', '0');
      volumeInputEl.style.setProperty('--attr-max', '100');
    }
    if (volumeValueEl) {
      volumeValueEl.textContent = String(vol100);
      volumeValueEl.classList.toggle('is-muted', state.audio.muted);
    }
  }

  function renderDisplay() {
    const current = state.display.theme;
    const resolved = resolveTheme(current);
    for (const [themeId, btn] of themeButtons.entries()) {
      const selected = themeId === current;
      btn.setAttribute('aria-pressed', selected ? 'true' : 'false');
      btn.classList.toggle('is-active', selected);
    }
    if (systemHintEl) {
      systemHintEl.textContent = current === 'system'
        ? 'Following device preference (currently ' + resolved + ').'
        : 'Pinned to ' + current + ' mode across Newborg games.';
    }
    for (const opt of displayOptions) {
      const control = optionControls.get(opt.id);
      if (!control) continue;
      if (opt.type === 'toggle') {
        control.checked = Boolean(state.display.options[opt.id]);
      } else {
        control.value = String(state.display.options[opt.id] ?? '');
      }
    }
  }

  function buildGamePanel(panelInner) {
    const slotContainer = createEl('div', 'ngl-game-slot');
    panelInner.appendChild(slotContainer);
    if (gameSlotMounted) return;
    gameSlotMounted = true;
    if (typeof config.gameSlot === 'function') {
      config.gameSlot(slotContainer, api);
    } else if (config.gameSlot && typeof config.gameSlot === 'object') {
      slotContainer.appendChild(config.gameSlot);
    }
  }

  function buildControlsPanel(panelInner) {
    const intro = createEl(
      'p',
      'ngl-section-hint',
      'Click any keycap to rebind. Press Escape to cancel. Conflicting keys swap automatically.'
    );
    panelInner.appendChild(intro);

    noticeEl = createEl('div', 'ngl-notice');
    noticeEl.setAttribute('role', 'status');
    noticeEl.setAttribute('aria-live', 'polite');
    noticeEl.hidden = !conflictMessage;
    panelInner.appendChild(noticeEl);

    controlsListEl = createEl('div', 'ngl-actions-list');
    panelInner.appendChild(controlsListEl);

    const footer = createEl('div', 'ngl-section-footer');
    const resetBtn = createEl('button', 'ngl-btn ngl-btn-secondary', 'Reset Defaults');
    resetBtn.type = 'button';
    resetBtn.addEventListener('click', resetBindings);
    footer.appendChild(resetBtn);
    panelInner.appendChild(footer);

    renderControls();
  }

  function buildAudioPanel(panelInner) {
    const card = createEl('div', 'ngl-group');

    const toggleRow = createEl('div', 'ngl-setting-row');
    const toggleLabel = createEl('label', 'ngl-setting-label');
    const muteId = uid + '-sfx';
    toggleLabel.setAttribute('for', muteId);
    toggleLabel.appendChild(createEl('span', 'ngl-setting-name', 'Sound effects'));
    toggleLabel.appendChild(createEl('span', 'ngl-setting-desc', 'Enable or mute in-game audio cues.'));

    muteInputEl = createEl('input', 'ngl-switch');
    muteInputEl.type = 'checkbox';
    muteInputEl.id = muteId;
    muteInputEl.setAttribute('switch', '');
    muteInputEl.setAttribute('role', 'switch');
    muteInputEl.addEventListener('change', () => {
      setMuted(!muteInputEl.checked);
    });

    toggleRow.appendChild(toggleLabel);
    toggleRow.appendChild(muteInputEl);
    card.appendChild(toggleRow);

    const sliderRow = createEl('div', 'ngl-setting-row ngl-setting-row-stack');
    const sliderHead = createEl('div', 'ngl-slider-head');
    const volId = uid + '-volume';
    const sliderLabel = createEl('label', 'ngl-setting-name', 'Volume');
    sliderLabel.setAttribute('for', volId);

    volumeValueEl = createEl('span', 'ngl-volume-value');
    volumeValueEl.setAttribute('aria-live', 'polite');

    sliderHead.appendChild(sliderLabel);
    sliderHead.appendChild(volumeValueEl);

    volumeInputEl = createEl('input', 'ngl-slider');
    volumeInputEl.type = 'range';
    volumeInputEl.id = volId;
    volumeInputEl.min = '0';
    volumeInputEl.max = '100';
    volumeInputEl.step = '1';
    volumeInputEl.addEventListener('input', () => {
      const next = Number(volumeInputEl.value) / 100;
      setVolume(next);
    });

    const sliderMeta = createEl('div', 'ngl-slider-scale');
    sliderMeta.setAttribute('aria-hidden', 'true');
    sliderMeta.appendChild(createEl('span', '', '0'));
    sliderMeta.appendChild(createEl('span', '', '100'));

    sliderRow.appendChild(sliderHead);
    sliderRow.appendChild(volumeInputEl);
    sliderRow.appendChild(sliderMeta);
    card.appendChild(sliderRow);

    panelInner.appendChild(card);
    renderAudio();
  }

  function buildDisplayPanel(panelInner) {
    if (themesEnabled) {
      const themeGroup = createEl('div', 'ngl-group');
      themeGroup.appendChild(createEl('div', 'ngl-setting-name', 'Theme'));

      const segmented = createEl('div', 'ngl-segmented');
      segmented.setAttribute('role', 'group');
      segmented.setAttribute('aria-label', 'Theme selection');

      const themeChoices = [
        { id: 'system', label: 'System' },
        { id: 'light', label: 'Light' },
        { id: 'dark', label: 'Dark' },
      ];
      for (const item of themeChoices) {
        const btn = createEl('button', 'ngl-segment-btn', item.label);
        btn.type = 'button';
        btn.setAttribute('aria-pressed', 'false');
        btn.addEventListener('click', () => setTheme(item.id));
        themeButtons.set(item.id, btn);
        segmented.appendChild(btn);
      }

      systemHintEl = createEl('p', 'ngl-setting-desc ngl-theme-hint');
      themeGroup.appendChild(segmented);
      themeGroup.appendChild(systemHintEl);
      panelInner.appendChild(themeGroup);
    }

    if (displayOptions.length > 0) {
      const optGroup = createEl('div', 'ngl-group');
      for (const opt of displayOptions) {
        const optId = uid + '-opt-' + opt.id;
        const row = createEl('div', 'ngl-setting-row');
        const label = createEl('label', 'ngl-setting-label');
        label.setAttribute('for', optId);
        label.appendChild(createEl('span', 'ngl-setting-name', opt.label || opt.id));
        if (opt.description) {
          label.appendChild(createEl('span', 'ngl-setting-desc', opt.description));
        }

        if (opt.type === 'toggle') {
          const input = createEl('input', 'ngl-switch');
          input.type = 'checkbox';
          input.id = optId;
          input.setAttribute('switch', '');
          input.setAttribute('role', 'switch');
          input.addEventListener('change', () => setDisplayOption(opt.id, input.checked));
          optionControls.set(opt.id, input);
          row.appendChild(label);
          row.appendChild(input);
        } else {
          const select = createEl('select', 'ngl-select');
          select.id = optId;
          const choices = Array.isArray(opt.choices) ? opt.choices : [];
          for (const choice of choices) {
            const optionEl = createEl('option', '', choice.label ?? String(choice.value));
            optionEl.value = String(choice.value);
            select.appendChild(optionEl);
          }
          select.addEventListener('change', () => setDisplayOption(opt.id, select.value));
          optionControls.set(opt.id, select);
          row.appendChild(label);
          row.appendChild(select);
        }
        optGroup.appendChild(row);
      }
      panelInner.appendChild(optGroup);
    }

    if (typeof config.displaySlot === 'function' && !displaySlotMounted) {
      displaySlotMounted = true;
      const slotContainer = createEl('div', 'ngl-display-slot');
      panelInner.appendChild(slotContainer);
      config.displaySlot(slotContainer, api);
    }

    renderDisplay();
  }

  function buildOnlinePanel(panelInner) {
    const slotContainer = createEl('div', 'ngl-online-slot');
    panelInner.appendChild(slotContainer);
    if (onlineSlotMounted) return;
    onlineSlotMounted = true;
    if (typeof config.onlineSlot === 'function') {
      config.onlineSlot(slotContainer, api);
    } else if (config.onlineSlot && typeof config.onlineSlot === 'object') {
      slotContainer.appendChild(config.onlineSlot);
    }
  }

  function buildRulesPanel(panelInner) {
    const slotContainer = createEl('div', 'ngl-rules-slot');
    panelInner.appendChild(slotContainer);
    if (rulesSlotMounted) return;
    rulesSlotMounted = true;
    if (typeof config.rulesSlot === 'function') {
      config.rulesSlot(slotContainer, api);
    } else if (config.rulesSlot && typeof config.rulesSlot === 'object') {
      slotContainer.appendChild(config.rulesSlot);
    }
  }

  function isPointOutsideDialog(event) {
    if (!dialog) return false;
    const rect = dialog.getBoundingClientRect();
    return (
      event.clientX < rect.left ||
      event.clientX > rect.right ||
      event.clientY < rect.top ||
      event.clientY > rect.bottom
    );
  }

  function handleCaptureKeydown(event) {
    if (!openState || !capturing) return;
    if (event.repeat) return;

    event.preventDefault();
    event.stopPropagation();
    if (typeof event.stopImmediatePropagation === 'function') {
      event.stopImmediatePropagation();
    }

    if (event.code === 'Escape') {
      cancelCapture();
      return;
    }

    const code = extractCode(event);
    if (!code) return;

    const target = capturing;
    capturing = null;
    setBinding(target.actionId, target.slotIndex, code);
  }

  function handleMediaChange() {
    if (state.display.theme === 'system') {
      applyThemeToDocument('system');
      renderDisplay();
    }
  }

  function handleStorageEvent(event) {
    if (!event || event.key !== THEME_STORAGE_KEY) return;
    if (typeof event.newValue === 'string' && VALID_THEMES.includes(event.newValue)) {
      state.display.theme = event.newValue;
      applyThemeToDocument(event.newValue);
      renderDisplay();
    }
  }

  function handleTablistKeydown(event) {
    const keys = ['ArrowLeft', 'ArrowRight', 'Home', 'End'];
    if (!keys.includes(event.key)) return;
    const order = availableTabs.map((t) => t.id);
    const idx = order.indexOf(activeTab);
    if (idx === -1) return;

    let nextIdx = idx;
    if (event.key === 'ArrowRight') nextIdx = (idx + 1) >= order.length ? 0 : idx + 1;
    if (event.key === 'ArrowLeft') nextIdx = (idx - 1) < 0 ? order.length - 1 : idx - 1;
    if (event.key === 'Home') nextIdx = 0;
    if (event.key === 'End') nextIdx = order.length - 1;

    event.preventDefault();
    const nextId = order[nextIdx];
    setTab(nextId);
    const btn = tabButtons.get(nextId);
    if (btn) btn.focus();
  }

  function handleDialogCancel(event) {
    if (capturing) {
      event.preventDefault();
      cancelCapture();
    }
  }

  function handleDialogClose() {
    capturing = null;
    if (!openState) return;
    openState = false;
    if (onOpenChange) onOpenChange(false);
  }

  function handleDialogPointerDown(event) {
    pressedOutside = isPointOutsideDialog(event);
  }

  function handleDialogPointerUp(event) {
    if (pressedOutside && isPointOutsideDialog(event)) {
      close();
    }
    pressedOutside = false;
  }

  function isSmallViewport() {
    if (typeof window === 'undefined') return false;
    return window.innerWidth <= 640 || window.innerHeight <= 540;
  }

  function syncDialogHeight() {
    if (!dialog || !dialog.open || !sheetEl || !bodyEl) return;
    if (isSmallViewport()) {
      dialog.style.removeProperty('height');
      return;
    }

    const dialogRect = dialog.getBoundingClientRect();
    const borderY = Math.max(0, Math.ceil(dialogRect.height - dialog.clientHeight));
    const headerH = headerEl ? headerEl.getBoundingClientRect().height : 0;
    const tablistH = tablistEl ? tablistEl.getBoundingClientRect().height : 0;
    const chromeHeight = Math.ceil(headerH + tablistH + borderY);

    const bodyWidth = Math.floor(bodyEl.getBoundingClientRect().width);
    let maxPanelHeight = 0;

    for (const panel of tabPanels.values()) {
      if (panel.dataset.nglNoMeasure === '1') continue;
      const wasHidden = panel.hidden;
      if (wasHidden) {
        panel.style.position = 'absolute';
        panel.style.visibility = 'hidden';
        panel.style.pointerEvents = 'none';
        panel.style.left = '0';
        panel.style.top = '0';
        panel.style.width = bodyWidth > 0 ? bodyWidth + 'px' : 'auto';
        panel.hidden = false;
      }
      const h = Math.ceil(panel.scrollHeight);
      if (h > maxPanelHeight) maxPanelHeight = h;
      if (wasHidden) {
        panel.hidden = true;
        panel.style.removeProperty('position');
        panel.style.removeProperty('visibility');
        panel.style.removeProperty('pointer-events');
        panel.style.removeProperty('left');
        panel.style.removeProperty('top');
        panel.style.removeProperty('width');
      }
    }

    const maxViewportHeight = Math.max(240, Math.floor(window.innerHeight - 32));
    const desiredHeight = Math.min(chromeHeight + maxPanelHeight + 2, maxViewportHeight);
    dialog.style.height = desiredHeight + 'px';
  }

  function handleWindowResize() {
    if (openState) {
      syncDialogHeight();
    }
  }

  function ensureDialog() {
    if (dialog || typeof document === 'undefined' || !document.body) return;

    dialog = createEl('dialog', 'ngl-settings-dialog');
    dialog.setAttribute('aria-labelledby', uid + '-title');
    dialog.setAttribute('closedby', 'any');

    const sheet = createEl('div', 'ngl-settings-sheet');
    sheetEl = sheet;

    const grab = createEl('div', 'ngl-grab-handle');
    grab.setAttribute('aria-hidden', 'true');
    sheet.appendChild(grab);

    const header = createEl('header', 'ngl-settings-header');
    headerEl = header;
    const headingWrap = createEl('div', 'ngl-settings-heading');
    const titleEl = createEl('h1', 'ngl-settings-title', title);
    titleEl.id = uid + '-title';
    headingWrap.appendChild(titleEl);
    if (subtitle) {
      const subtitleEl = createEl('p', 'ngl-settings-subtitle', subtitle + ' · ');
      const hubLink = createEl('a', null, 'Newborg Game Labs');
      hubLink.href = 'https://knybbe.github.io/newborg-game-labs/';
      hubLink.style.color = 'inherit';
      hubLink.style.textUnderlineOffset = '2px';
      subtitleEl.appendChild(hubLink);
      headingWrap.appendChild(subtitleEl);
    }

    const closeBtn = createEl('button', 'ngl-close-btn', '×');
    closeBtn.type = 'button';
    closeBtn.setAttribute('aria-label', 'Close settings');
    closeBtn.addEventListener('click', close);

    header.appendChild(headingWrap);
    header.appendChild(closeBtn);
    sheet.appendChild(header);

    const tablist = createEl('div', 'ngl-tablist');
    tablistEl = tablist;
    tablist.setAttribute('role', 'tablist');
    tablist.setAttribute('aria-label', 'Settings sections');
    tablist.setAttribute('focusgroup', 'tablist nomemory');
    tablist.addEventListener('keydown', handleTablistKeydown);

    for (const tab of availableTabs) {
      const btn = createEl('button', 'ngl-tab', tab.label);
      btn.type = 'button';
      btn.id = uid + '-tab-' + tab.id;
      btn.setAttribute('role', 'tab');
      btn.setAttribute('aria-selected', tab.id === activeTab ? 'true' : 'false');
      btn.setAttribute('tabindex', tab.id === activeTab ? '0' : '-1');
      if (tab.id === activeTab) {
        btn.setAttribute('focusgroupstart', '');
      }
      btn.addEventListener('click', () => setTab(tab.id));
      tabButtons.set(tab.id, btn);
      tablist.appendChild(btn);
    }
    sheet.appendChild(tablist);

    const body = createEl('div', 'ngl-settings-body');
    bodyEl = body;
    for (const tab of availableTabs) {
      const panel = createEl('div', 'ngl-tabpanel');
      panel.setAttribute('role', 'tabpanel');
      panel.setAttribute('aria-labelledby', uid + '-tab-' + tab.id);
      if (tab.id !== activeTab) {
        panel.hidden = true;
      } else {
        panel.setAttribute('tabindex', '0');
      }

      const inner = createEl('div', 'ngl-tabpanel-inner');
      if (tab.id === 'game') buildGamePanel(inner);
      if (tab.id === 'controls') buildControlsPanel(inner);
      if (tab.id === 'audio') buildAudioPanel(inner);
      if (tab.id === 'display') buildDisplayPanel(inner);
      if (tab.id === 'rules') buildRulesPanel(inner);
      if (tab.id === 'online') {
        // Online content scrolls inside the body; it never grows the shared dialog height.
        panel.dataset.nglNoMeasure = '1';
        buildOnlinePanel(inner);
      }

      panel.appendChild(inner);
      tabPanels.set(tab.id, panel);
      body.appendChild(panel);
    }
    sheet.appendChild(body);
    dialog.appendChild(sheet);

    dialog.addEventListener('cancel', handleDialogCancel);
    dialog.addEventListener('close', handleDialogClose);

    // Fallback light-dismiss for browsers without native closedby support.
    if (typeof HTMLDialogElement !== 'undefined' && !('closedBy' in HTMLDialogElement.prototype)) {
      dialog.addEventListener('pointerdown', handleDialogPointerDown);
      dialog.addEventListener('pointerup', handleDialogPointerUp);
    }

    document.body.appendChild(dialog);
  }

  function open(tab) {
    if (destroyed) return;
    ensureDialog();
    if (typeof tab === 'string' && validTabIds.has(tab)) {
      setTab(tab);
    }
    const wasOpen = openState;
    openState = true;
    if (dialog && !dialog.open) {
      if (typeof dialog.showModal === 'function') {
        dialog.showModal();
        const initialClose = dialog.querySelector('.ngl-close-btn');
        if (initialClose) initialClose.focus({ preventScroll: true });
      } else {
        dialog.setAttribute('open', '');
      }
    }
    if (!wasOpen && onOpenChange) {
      onOpenChange(true);
    }
    syncDialogHeight();
    if (typeof requestAnimationFrame === 'function') {
      requestAnimationFrame(() => {
        if (openState) syncDialogHeight();
      });
    }
  }

  function close() {
    if (destroyed) return;
    cancelCapture();
    const wasOpen = openState;
    openState = false;
    if (dialog && dialog.open) {
      if (typeof dialog.close === 'function') {
        dialog.close();
      } else {
        dialog.removeAttribute('open');
      }
    }
    if (wasOpen && onOpenChange) {
      onOpenChange(false);
    }
  }

  function toggle(tab) {
    if (openState && (!tab || tab === activeTab)) {
      close();
    } else {
      open(tab);
    }
  }

  function destroy() {
    if (destroyed) return;
    destroyed = true;
    capturing = null;
    if (openState) {
      openState = false;
      if (onOpenChange) onOpenChange(false);
    }
    if (typeof document !== 'undefined') {
      document.removeEventListener('keydown', handleCaptureKeydown, true);
    }
    if (typeof window !== 'undefined') {
      window.removeEventListener('storage', handleStorageEvent);
      window.removeEventListener('resize', handleWindowResize);
      window.removeEventListener('orientationchange', handleWindowResize);
    }
    if (mediaQuery && typeof mediaQuery.removeEventListener === 'function') {
      mediaQuery.removeEventListener('change', handleMediaChange);
    }
    if (dialog) {
      dialog.removeEventListener('cancel', handleDialogCancel);
      dialog.removeEventListener('close', handleDialogClose);
      dialog.removeEventListener('pointerdown', handleDialogPointerDown);
      dialog.removeEventListener('pointerup', handleDialogPointerUp);
      if (dialog.open && typeof dialog.close === 'function') {
        dialog.close();
      }
      dialog.remove();
      dialog = null;
      sheetEl = null;
      headerEl = null;
      tablistEl = null;
      bodyEl = null;
    }
  }

  const api = {
    open,
    close,
    toggle,
    isOpen: () => openState,
    isCapturing: () => Boolean(capturing),
    setTab,
    matchesAction,
    getActionForEvent,
    getActionCodes,
    setBinding,
    resetBindings,
    resetAll,
    getAudio: () => ({
      enabled: audioEnabled,
      muted: state.audio.muted,
      volume: state.audio.volume,
    }),
    setMuted,
    setVolume,
    getDisplay: () => ({
      theme: state.display.theme,
      resolvedTheme: resolveTheme(state.display.theme),
      options: { ...state.display.options },
    }),
    setTheme,
    setDisplayOption,
    getState: snapshotState,
    syncLayout: syncDialogHeight,
    destroy,
  };

  // Apply active theme right away when running in a browser.
  if (typeof document !== 'undefined') {
    applyThemeToDocument(state.display.theme);
    document.addEventListener('keydown', handleCaptureKeydown, true);
  }
  if (typeof window !== 'undefined') {
    window.addEventListener('storage', handleStorageEvent);
    window.addEventListener('resize', handleWindowResize);
    window.addEventListener('orientationchange', handleWindowResize);
  }
  if (typeof globalThis !== 'undefined' && typeof globalThis.matchMedia === 'function') {
    try {
      mediaQuery = globalThis.matchMedia('(prefers-color-scheme: dark)');
      if (typeof mediaQuery.addEventListener === 'function') {
        mediaQuery.addEventListener('change', handleMediaChange);
      }
    } catch {
      // Ignore matchMedia listener errors in partial environments.
    }
  }

  return api;
}

if (typeof globalThis !== 'undefined') {
  globalThis.NewborgSettings = {
    createGameSettings,
    formatKeyCode,
  };
}
