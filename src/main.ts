import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import '../design-system/tokens.css';
import '../design-system/styles.css';
import '../design-system/components.js';
import './app.css';

declare const SottoUI: typeof sharedUI;
const ui = SottoUI;
const pages = {
  History: 'history',
  Models: 'models',
  'Hotkeys & Audio': 'keys',
  Dictionary: 'dictionary',
  Settings: 'settings',
};
const languages: [string, string][] = [
  ['', 'Auto-detect'],
  ['en', 'English'],
  ['fr', 'French'],
  ['es', 'Spanish'],
  ['de', 'German'],
  ['it', 'Italian'],
  ['pt', 'Portuguese'],
  ['nl', 'Dutch'],
  ['ja', 'Japanese'],
  ['zh', 'Chinese'],
  ['ko', 'Korean'],
  ['ar', 'Arabic'],
  ['ru', 'Russian'],
];
type Page = keyof typeof pages;
type Model = { name: string; path: string; backend: string; bytes: number };
type Catalog = { models: Model[]; engines: string[]; downloads: [string, number][] };
let catalog: Catalog = { models: [], engines: [], downloads: [] };
let devices: string[] = [];
let loginEnabled = false;
let ready = false;
let recording = false;
let progress: { name: string; percent: number } | null = null;
let capturing = false;
let editingId: number | null = null;
let appVersion = '';
let availableVersion: string | null = null;
let checkingUpdates = false;
type Settings = {
  binding: number[];
  toggle: boolean;
  microphone: string;
  keep_audio: boolean;
  folder: string;
  cli: string;
  idle: number;
  theme: string;
  style: string;
  shortcut: string;
  paste: boolean;
  restore_clipboard: boolean;
  model: string;
  language: string;
  adapt_voice: boolean;
  style_notes: string;
};
type Snapshot = {
  settings: Settings;
  history: [number, number, string, number, boolean][];
  words: [string, string][];
  learned: [string, number][];
};
type Access = { microphone: string; accessibility: boolean };
const pane = document.querySelector<HTMLElement>('.pane')!;
const rail = document.querySelector<HTMLElement>('.rail')!;
let data: Snapshot;
let active: Page = 'History';
let timeout: number;
function notify(value: unknown) {
  const notice = document.querySelector('#notice')!;
  notice.textContent = String(value);
  clearTimeout(timeout);
  timeout = window.setTimeout(() => (notice.textContent = ''), 3500);
}
function escapeText(text: string) {
  const node = document.createElement('span');
  node.textContent = text;
  return node.innerHTML;
}
function escapeAttr(text: string) {
  return escapeText(text).replaceAll('"', '&quot;').replaceAll("'", '&#39;');
}
function historyView() {
  const rows = data.history.map(([time, ms, text]) => [
    new Date(time * 1000).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' }),
    Math.floor(ms / 60000) + ':' + String(Math.floor(ms / 1000) % 60).padStart(2, '0'),
    escapeText(text || 'Recording saved · Retry transcription'),
  ]);
  return rows.length
    ? ui.historyRows(rows.length, rows)
    : `<div class="empty">${ui.icon('history')}<strong>No dictations yet</strong>
    <p>${data.settings.toggle ? 'Press' : 'Hold'} <kbd>${escapeText(data.settings.shortcut)}</kbd> to dictate.</p></div>`;
}
function shortName(file: string) {
  return file
    .replace(/^ggml-/, 'Whisper ')
    .replace(/\.bin$/, '')
    .replaceAll('-', ' ');
}
function modelView() {
  const s = data.settings;
  const installed = catalog.models
    .map((m, i) => {
      const selected = m.path === s.model;
      const available = m.backend !== 'External CLI' || s.cli;
      const action =
        selected && available
          ? '<span class="ready">✓ Active</span>'
          : available
            ? '<button data-action="model">Use model</button>'
            : '<small>Needs CLI</small>';
      return `<div class="model" data-index="${i}"><div><strong>${escapeText(shortName(m.name))}</strong> <small>${Math.round(m.bytes / 1e6)} MB</small>
    <div class="tags"><span>${s.cli ? 'Custom CLI' : m.backend}</span></div><p class="path">${escapeText(m.path)}</p></div><div class="model-action">${action}</div></div>`;
    })
    .join('');
  const downloads = catalog.downloads
    .filter(([name]) => !catalog.models.some((m) => m.name === name))
    .map(
      ([name, size]) =>
        `<div class="model"><div><strong>${shortName(name)}</strong> <small>${Math.round(size / 1e6)} MB</small><div class="tags"><span>Whisper · Metal</span><span>Multilingual</span></div></div>
    ${progress?.name === name ? `<progress value="${progress.percent}" max="100"></progress> ${progress.percent}%` : `<button data-action="download" data-file="${name}" ${progress ? 'disabled' : ''}>${ui.icon('download')}Download</button>`}</div>`,
    )
    .join('');
  return (
    '<h3>On this Mac</h3>' +
    (installed || '<p>No local models found. Choose a folder in Settings or download a model.</p>') +
    (downloads ? '<h3>Available to download</h3>' + downloads : '')
  );
}
function hotkeys() {
  const s = data.settings;
  return (
    ui.field('Dictation shortcut', ui.hotkey()) +
    ui.field(
      'Mode',
      ui.segments('mode', ['Push-to-Talk', 'Toggle'], s.toggle ? 'Toggle' : 'Push-to-Talk'),
    ) +
    (ready
      ? '<p>Press Esc to cancel a recording.</p>'
      : '<p>Global shortcuts unavailable. Check Accessibility and Input Monitoring in Settings.</p>')
  );
}
function microphoneOptions() {
  const current = data.settings.microphone;
  const names = [...new Set(['', ...devices, current])];
  return names
    .map(
      (n) =>
        `<option value="${escapeText(n).replaceAll('"', '&quot;')}" ${n === current ? 'selected' : ''}>${n ? escapeText(n) + (devices.includes(n) ? '' : ' (disconnected)') : 'System default'}</option>`,
    )
    .join('');
}
function languageOptions() {
  const current = data.settings.language || '';
  return languages
    .map(
      ([code, label]) =>
        `<option value="${code}" ${code === current ? 'selected' : ''}>${label}</option>`,
    )
    .join('');
}
function engineForm() {
  return `<h3>Local engine</h3><form id="engine">
    ${ui.field('Language', `<select name="language" aria-label="Language">${languageOptions()}</select>`)}
    <p>Pinning a language skips Whisper language detection on every dictation for faster transcription.</p>
    ${ui.field('Model folder', '<input name="folder" placeholder="Automatic discovery" aria-label="Model folder">')}
    ${ui.field('CLI executable', '<input name="cli" placeholder="Built-in engines" aria-label="CLI executable">')}
    <p>Optional trusted local executable. Sotto passes -m MODEL -f WAV -nt and reads text from stdout.</p>
    ${catalog.engines.length ? `<details><summary>Detected executables</summary>${catalog.engines.map((e) => `<p class="path">${escapeText(e)}</p>`).join('')}</details>` : ''}
    ${ui.field('Unload after inactivity', '<select name="idle" aria-label="Unload after inactivity"><option value="0">Keep warm</option><option value="1">1 minute</option><option value="5">5 minutes</option><option value="15">15 minutes</option></select>')}
    <button>Save engine settings</button></form>`;
}
function updatesSectionHtml() {
  return ui.field(
    appVersion ? `Sotto v${escapeText(appVersion)}` : 'Sotto',
    availableVersion
      ? `<button data-action="install-update" data-version="${escapeAttr(availableVersion)}" class="primary">Install v${escapeText(availableVersion)} &amp; restart</button>`
      : `<button data-action="check-updates" ${checkingUpdates ? 'disabled' : ''}>${checkingUpdates ? 'Checking…' : 'Check for updates'}</button>`,
  );
}
function syncUpdatesSection() {
  const box = pane.querySelector('#updates-section');
  if (box) box.innerHTML = updatesSectionHtml();
}
function learnedSectionHtml() {
  return data.learned.length
    ? `<div class="learned-list">${data.learned
        .map(
          ([term, uses]) =>
            `<span class="chip" title="Used ${uses}×">${escapeText(term)}<button type="button" data-action="forget-term" data-term="${escapeAttr(term)}" aria-label="Forget ${escapeAttr(term)}">×</button></span>`,
        )
        .join('')}</div>
      <button type="button" data-action="clear-learned" class="subtle">Reset learned vocabulary</button>`
    : '<p>Sotto will automatically learn names, jargon, and edits as you dictate and correct transcripts in History.</p>';
}
function voiceLearningSection() {
  const s = data.settings;
  return `<h3>Voice adaptation</h3>
    ${ui.field('Learn how I talk', ui.toggle('Adapt locally to your vocabulary, phrasing, and edits', s.adapt_voice, 'adapt_voice'))}
    <form id="voice-style">
      <textarea name="style_notes" rows="2" maxlength="300" aria-label="Personal style and vocabulary" placeholder="Optional: names, project terms, or style hints (e.g. Sotto, Tauri, casual contractions)…">${escapeText(s.style_notes || '')}</textarea>
      <button>Save style notes</button>
    </form>
    <h3>Learned from your dictations</h3>
    <div id="learned-section">${learnedSectionHtml()}</div>`;
}
function content(page: Page) {
  const s = data.settings;
  switch (page) {
    case 'History':
      return historyView();
    case 'Models':
      return modelView();
    case 'Hotkeys & Audio':
      return (
        hotkeys() +
        ui.field(
          'Microphone',
          `<select id="mic" aria-label="Microphone">${microphoneOptions()}</select>`,
        ) +
        ui.field('History', ui.toggle('Keep audio for replay and re-transcription', s.keep_audio))
      );
    case 'Dictionary':
      return (
        `<form id="replace-form"><input name="phrase" placeholder="Spoken phrase" aria-label="Spoken phrase" maxlength="128" required>
        <input name="replacement" aria-label="Replacement" placeholder="Replacement" maxlength="512" required>
        <button class="primary">Save</button></form>
        <ul>${data.words.map(([phrase, text], i) => `<li data-index="${i}">${escapeText(phrase)} → ${escapeText(text)}${ui.iconButton('trash', 'Remove replacement', 'remove')}</li>`).join('')}</ul>
        <p>Whole words and phrases match regardless of case. Edit any entry in History to teach Sotto automatically.</p>` +
        voiceLearningSection()
      );
    case 'Settings':
      return (
        ui.field('Appearance', ui.segments('theme', ['Light', 'Dark'], s.theme, true)) +
        ui.field('Dictation HUD', ui.segments('style', ui.styles, s.style)) +
        ui.field('Auto-paste', ui.toggle('Paste into the active app', s.paste, 'paste')) +
        ui.field(
          'Clipboard',
          ui.toggle('Keep transcript on clipboard', !s.restore_clipboard, 'clipboard'),
        ) +
        '<p>Turn off to restore the previous clipboard after pasting. Switching apps skips automatic paste.</p>' +
        ui.field('Startup', ui.toggle('Launch at login', loginEnabled, 'login')) +
        '<p>Open Sotto in the menu bar when you sign in.</p>' +
        hotkeys() +
        engineForm() +
        `<h3>Updates</h3><div id="updates-section">${updatesSectionHtml()}</div>` +
        '<h3>Permissions</h3><div class="permissions"></div><p>Choose a permission to open System Settings.</p>'
      );
  }
}
function render() {
  document.documentElement.dataset.theme = data.settings.theme.toLowerCase();
  rail
    .querySelectorAll('button')
    .forEach((b) => b.setAttribute('aria-pressed', String(b.dataset.page === active)));
  const tools =
    active === 'History'
      ? `<button data-action="dictate" class="primary">${ui.icon(recording ? 'stop' : 'mic')}${recording ? 'Stop' : 'Dictate'}</button>`
      : active === 'Models'
        ? '<button data-action="scan">Rescan</button>'
        : '';
  pane.innerHTML = `<div class="heading"><h2>${active}</h2>${tools}</div>${content(active)}`;
  const key = pane.querySelector('kbd');
  if (key) key.textContent = capturing ? 'Press a shortcut…' : data.settings.shortcut;
  pane.querySelectorAll<HTMLElement>('[data-entry]').forEach((row) => {
    const entry = data.history[Number(row.dataset.entry)];
    if (!entry) return;
    row.dataset.id = String(entry[3]);
    row.querySelectorAll<HTMLButtonElement>('[data-action=play],[data-action=transcribe]').forEach((b) => {
      b.disabled = !entry[4];
      b.title = b.disabled
        ? 'No saved audio. Enable retention in Hotkeys & Audio.'
        : b.dataset.action === 'play'
          ? 'Replay'
          : 'Re-transcribe';
    });
    if (!entry[2]) {
      row.querySelector('[data-action=copy]')?.remove();
      row.querySelector('[data-action=edit]')?.remove();
      const retry = row.querySelector<HTMLButtonElement>('[data-action=transcribe]');
      if (retry) {
        retry.classList.add('retry-clip');
        retry.append(' Retry');
      }
      return;
    }
    if (editingId === entry[3]) {
      const p = row.querySelector('p');
      if (p) {
        const form = document.createElement('form');
        form.className = 'inline-edit';
        form.dataset.editId = String(entry[3]);
        form.innerHTML = `<textarea name="text" rows="2" aria-label="Correct transcript">${escapeText(entry[2])}</textarea>
          <div class="inline-edit-actions"><button class="primary">Save &amp; learn</button><button type="button" data-action="cancel-edit">Cancel</button></div>`;
        p.replaceWith(form);
        const ta = form.querySelector('textarea')!;
        ta.focus();
        ta.setSelectionRange(ta.value.length, ta.value.length);
      }
    }
  });
  for (const name of ['folder', 'cli', 'idle', 'language'] as const) {
    const input = pane.querySelector<HTMLInputElement | HTMLSelectElement>(`[name="${name}"]`);
    if (input) input.value = String(data.settings[name] ?? '');
  }
  void refreshPermissions().catch(notify);
}
async function refreshPermissions() {
  const box = pane.querySelector('.permissions');
  if (!box || document.hidden) return;
  const { microphone, accessibility } = await invoke<Access>('permissions');
  const pill = (kind: string, label: string, status: string) =>
    `<button data-permission="${kind}" aria-pressed="${status === 'Granted'}">${label} · ${status}</button>`;
  const html =
    pill('microphone', 'Mic', microphone) +
    pill('accessibility', 'Accessibility', accessibility ? 'Granted' : 'Required') +
    (!ready ? pill('input', 'Input Monitoring', 'Check access') : '');
  if (box.innerHTML !== html) box.innerHTML = html;
}
async function refresh() {
  data = await invoke<Snapshot>('snapshot');
  render();
}
async function save(change: Partial<Settings>) {
  const settings = { ...data.settings, ...change };
  await invoke('save_settings', { settings });
  data.settings = settings;
  render();
}
async function scan(force = false) {
  catalog = await invoke<Catalog>(force ? 'catalog' : 'cached_catalog');
  if (active === 'Models' || active === 'Settings') render();
}
async function recorder(enabled: boolean) {
  await invoke('record_shortcut', { enabled });
  capturing = enabled;
  const button = pane.querySelector('.recorder');
  if (button) {
    button.classList.toggle('recording', capturing);
    button.querySelector('kbd')!.textContent = capturing ? 'Press a shortcut…' : data.settings.shortcut;
  }
}
let context: AudioContext | undefined;
let source: AudioBufferSourceNode | undefined;
async function replay(id: number) {
  source?.stop();
  context ??= new AudioContext();
  await context.resume();
  const wav = await invoke<ArrayBuffer>('clip', { id });
  const audio = await context.decodeAudioData(wav);
  source = context.createBufferSource();
  source.buffer = audio;
  source.connect(context.destination);
  source.start();
}
const update = document.querySelector<HTMLElement>('#update')!;
const installButton = update.querySelector('button')!;
async function refreshUpdate() {
  const version = await invoke<string | null>('available_update');
  availableVersion = version;
  update.hidden = !version;
  update.querySelector('span')!.textContent = version ? `Sotto ${version} available` : '';
  installButton.dataset.version = version ?? '';
  syncUpdatesSection();
}
async function checkUpdates() {
  if (checkingUpdates) return;
  checkingUpdates = true;
  syncUpdatesSection();
  try {
    const found = await invoke<string | null>('check_for_updates');
    await refreshUpdate();
    notify(
      found
        ? `Sotto v${found} is available — click Install to update.`
        : `You’re up to date${appVersion ? ` (v${appVersion})` : ''}.`,
    );
  } finally {
    checkingUpdates = false;
    syncUpdatesSection();
  }
}

async function click(b: HTMLButtonElement) {
  const { action, page, permission, group, value } = b.dataset;
  if (capturing && action !== 'record') await recorder(false);
  if (page) {
    active = page as Page;
    editingId = null;
    pane.scrollTop = 0;
    render();
    return;
  }
  if (permission) return invoke('open_permission', { kind: permission });
  if (group === 'mode') return save({ toggle: value === 'Toggle' });
  if (group && value) return save({ [group]: value });
  const index = Number(b.closest<HTMLElement>('[data-index]')?.dataset.index);
  switch (action) {
    case 'check-updates':
      return checkUpdates();
    case 'install-update':
      if (recording || progress) {
        notify('Finish recording or downloading models before updating.');
        return;
      }
      b.disabled = true;
      b.textContent = 'Updating…';
      try {
        await invoke('install_update', { version: b.dataset.version });
      } finally {
        b.disabled = false;
        b.textContent = 'Install and restart';
        void refreshUpdate().catch(notify);
      }
      break;
    case 'dictate':
      return invoke('dictate', { cancel: false });
    case 'model':
      return save({ model: catalog.models[index].path });
    case 'scan':
      return scan(true);
    case 'record':
      return recorder(!capturing);
    case 'edit': {
      const id = Number(b.closest<HTMLElement>('[data-entry]')!.dataset.id);
      editingId = editingId === id ? null : id;
      render();
      return;
    }
    case 'cancel-edit':
      editingId = null;
      render();
      return;
    case 'play':
    case 'transcribe': {
      const id = Number(b.closest<HTMLElement>('[data-entry]')!.dataset.id);
      if (action === 'play') return replay(id);
      return invoke('transcribe', { id });
    }
    case 'download': {
      const name = b.dataset.file!;
      progress = { name, percent: 0 };
      render();
      try {
        const model = await invoke<string>('download', { name });
        await save({ model, cli: '' });
        await scan(true);
      } finally {
        progress = null;
        if (active === 'Models') render();
      }
      return;
    }
    case 'copy': {
      const id = Number(b.closest<HTMLElement>('[data-entry]')!.dataset.id);
      const entry = data.history.find((row) => row[3] === id);
      if (entry) {
        await navigator.clipboard.writeText(entry[2]);
        notify('Copied');
      }
      break;
    }
    case 'remove':
      await invoke('replace_word', { phrase: data.words[index][0], replacement: null });
      await refresh();
      break;
    case 'forget-term':
      await invoke('remove_learned', { term: b.dataset.term! });
      await refresh();
      break;
    case 'clear-learned':
      await invoke('clear_learned');
      await refresh();
      notify('Learned vocabulary cleared');
      break;
  }
}
document.addEventListener('click', (e) => {
  const button = (e.target as Element).closest('button');
  if (button) void click(button).catch(notify);
});
pane.addEventListener('keydown', (e) => {
  if (e.isComposing) return;
  const ta = (e.target as Element).closest<HTMLTextAreaElement>('.inline-edit textarea');
  if (!ta) return;
  if (e.key === 'Escape') {
    e.preventDefault();
    editingId = null;
    render();
  } else if (e.key === 'Enter' && !e.shiftKey) {
    e.preventDefault();
    ta.form?.requestSubmit();
  }
});
pane.addEventListener('change', (e) => {
  const input = e.target as HTMLInputElement;
  if (input.id === 'mic') void save({ microphone: input.value }).catch(notify);
  if (input.name === 'login') {
    input.disabled = true;
    void invoke<boolean>('login', { enabled: input.checked })
      .then((value) => {
        loginEnabled = value;
      })
      .catch(notify)
      .finally(() => {
        input.checked = loginEnabled;
        input.disabled = false;
      });
    return;
  }
  if (input.matches('[role=switch]'))
    void save(
      input.name === 'clipboard'
        ? { restore_clipboard: !input.checked }
        : input.name === 'paste'
          ? { paste: input.checked }
          : input.name === 'adapt_voice'
            ? { adapt_voice: input.checked }
            : { keep_audio: input.checked },
    ).catch((err) => {
      render();
      notify(err);
    });
});
pane.addEventListener('submit', (e) => {
  e.preventDefault();
  const form = e.target as HTMLFormElement;
  const values = Object.fromEntries(new FormData(form));
  if (form.id === 'engine') {
    const expand = (v: FormDataEntryValue) => String(v ?? '').trim();
    const folderChanged = expand(values.folder) !== data.settings.folder;
    void save({
      folder: expand(values.folder),
      cli: expand(values.cli),
      idle: Number(values.idle),
      language: expand(values.language),
    })
      .then(() => (folderChanged ? scan(true) : undefined))
      .then(() => notify('Engine settings saved'))
      .catch(notify);
    return;
  }
  if (form.id === 'voice-style') {
    void save({ style_notes: String(values.style_notes ?? '').trim() })
      .then(() => notify('Voice style notes saved'))
      .catch(notify);
    return;
  }
  if (form.classList.contains('inline-edit')) {
    const id = Number(form.dataset.editId);
    const text = String(values.text ?? '').trim();
    void invoke<[string, string][]>('edit_history', { id, text })
      .then(async (learned) => {
        editingId = null;
        await refresh();
        if (learned.length) {
          const summary = learned
            .slice(0, 3)
            .map(([a, b]) => `${a} → ${b}`)
            .join(', ');
          notify(`Saved · Learned ${summary}`);
        } else {
          notify('Transcript updated');
        }
      })
      .catch(notify);
    return;
  }
  void invoke('replace_word', values).then(refresh).catch(notify);
});
async function start() {
  await listen('update-changed', () => void refreshUpdate().catch(notify));
  await listen('check-updates', () => void checkUpdates().catch(notify));
  appVersion = await invoke<string>('app_version').catch(() => '');
  void refreshUpdate().catch(notify);
  await listen('catalog-changed', () => void scan(false).catch(notify));
  await listen('history-changed', () => {
    void invoke<Snapshot>('snapshot')
      .then((next) => {
        data.history = next.history;
        data.words = next.words;
        data.learned = next.learned;
        if (active === 'History' && editingId === null) render();
        else if (active === 'Dictionary') {
          const learnedBox = pane.querySelector('#learned-section');
          if (learnedBox) learnedBox.innerHTML = learnedSectionHtml();
        }
      })
      .catch(notify);
  });
  await listen('copied', () => notify('Transcript copied'));
  await listen<string>('storage-error', (e) => notify(e.payload));
  await listen('settings-changed', () => void refresh().catch(notify));
  await listen<Page>('navigate', ({ payload }) => {
    active = payload;
    editingId = null;
    pane.scrollTop = 0;
    render();
  });
  await listen<boolean>('tap-ready', ({ payload }) => {
    ready = payload;
    if (active === 'Hotkeys & Audio' || active === 'Settings') render();
  });
  await listen<string>('stage', ({ payload }) => {
    recording = payload === 'Listening';
    const b = pane.querySelector('[data-action=dictate]');
    if (b)
      b.innerHTML =
        ui.icon(recording ? 'stop' : 'mic') +
        (recording ? 'Stop' : payload === 'Transcribing' ? 'Transcribing…' : 'Dictate');
  });
  await listen<[string, number[]]>('shortcut', ({ payload: [shortcut, binding] }) => {
    capturing = false;
    if (binding.length) void save({ shortcut, binding }).catch(notify);
    else render();
  });
  await listen<[string, number, number]>('download-progress', ({ payload: [name, done, size] }) => {
    if (progress?.name !== name) return;
    progress.percent = Math.round((done / size) * 100);
    if (active === 'Models') render();
  });
  window.addEventListener('blur', () => {
    if (capturing) void recorder(false).catch(notify);
  });
  loginEnabled = await invoke<boolean>('login', { enabled: null }).catch(() => false);
  ready = await invoke<boolean>('tap_ready');
  await refresh();
  void scan(false).catch(notify);
  const pollDevices = async () => {
    if (active !== 'Hotkeys & Audio' || document.hidden) return;
    const next = await invoke<string[]>('microphones');
    if (JSON.stringify(next) !== JSON.stringify(devices)) {
      devices = next;
      const mic = pane.querySelector('#mic');
      if (mic) mic.innerHTML = microphoneOptions();
    }
  };
  void pollDevices().catch(notify);
  setInterval(() => void pollDevices().catch(notify), 1500);
  rail.innerHTML = Object.entries(pages)
    .map(
      ([name, symbol]) =>
        `<button data-page="${name}" aria-pressed="${active === name}">${ui.icon(symbol)}${name}</button>`,
    )
    .join('');
  const poll = () => {
    if (active === 'Settings' && !document.hidden) void refreshPermissions().catch(notify);
  };
  window.addEventListener('focus', poll);
  setInterval(poll, 2000);
}
void start().catch((error) => {
  pane.textContent = 'Could not load Sotto. ' + error;
});
