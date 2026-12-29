const paths = {
  hud: 'M7 6h10a6 6 0 0 1 0 12H7A6 6 0 0 1 7 6ZM8 11v2m4-4v6m4-4v2',
  controls:
    'M4 7h3m5 0h8M4 17h8m5 0h3M7 7a2.5 2.5 0 1 0 5 0 2.5 2.5 0 1 0-5 0M12 17a2.5 2.5 0 1 0 5 0 2.5 2.5 0 1 0-5 0',
  keys: 'M9 9H6a3 3 0 1 1 3-3v12a3 3 0 1 1-3-3h12a3 3 0 1 1-3 3V6a3 3 0 1 1 3 3Z',
  audio: 'M3 10v4m4-8v12m5-15v18m5-14v10m4-7v4',
  models: 'm12 3 9 5-9 5-9-5zM3 12l9 5 9-5M3 16l9 5 9-5',
  history: 'M3 11a9 9 0 1 1 2 7M3 5v6h6m3-4v5l3 2',
  feedback: 'M5 10a7 7 0 0 1 14 0c0 5 2 5 2 7H3c0-2 2-2 2-7m5 10q2 2 4 0',
  menu: 'M5 4h14q2 0 2 2v12q0 2-2 2H5q-2 0-2-2V6q0-2 2-2ZM3 9h18M6 6.5h2',
  window: 'M5 4h14q2 0 2 2v12q0 2-2 2H5q-2 0-2-2V6q0-2 2-2ZM9 4v16',
  tokens: 'M12 3a9 9 0 1 0 0 18c5 0-2-7 5-7 7 0 4-11-5-11ZM7 11h.2M10 7.5h.2M15 8h.2M7.5 15h.2',
  sun: 'M8 12a4 4 0 1 0 8 0 4 4 0 1 0-8 0M12 2v2m0 16v2M2 12h2m16 0h2M5 5l1.5 1.5m11 11L19 19M5 19l1.5-1.5m11-11L19 5',
  moon: 'M20.5 14A9 9 0 0 1 10 3.5 9 9 0 1 0 20.5 14Z',
  mic: 'M9 6a3 3 0 0 1 6 0v6a3 3 0 0 1-6 0ZM5 11v1a7 7 0 0 0 14 0v-1m-7 8v3',
  copy: 'M10 9h9q2 0 2 2v8q0 2-2 2h-9q-2 0-2-2v-8q0-2 2-2ZM15 6V5q0-2-2-2H5Q3 3 3 5v8q0 2 2 2',
  trash: 'M3 6h18M9 6V3h6v3M5 6l1 14h12l1-14m-9 4v6m4-6v6',
  check: 'm5 12 4 4L19 6',
  play: 'M7 4v16l13-8Z',
  stop: 'M6 6h12v12H6z',
  retry: 'M4 10a8 8 0 1 1 1 7M4 4v6h6',
  download: 'M12 3v12m-5-5 5 5 5-5M4 16v4h16v-4',
  error: 'M3 12a9 9 0 1 0 18 0 9 9 0 1 0-18 0M12 8v5m0 3v.2',
  dictionary: 'M5 4h14v16H5q-2 0-2-2V6q0-2 2-2ZM3 17h16M8 8h6',
  settings:
    'M9 3h6l.6 3 3 1 2.4 5-2 2 .3 3-5 3-2.3-1-2.3 1-5-3 .3-3-2-2 2.4-5 3-1zM9 12a3 3 0 1 0 6 0 3 3 0 1 0-6 0',
  more: 'M5 12h.2M12 12h.2M19 12h.2',
};
const icon = (name) =>
  `<svg class="icon icon-${name}" viewBox="0 0 24 24" aria-hidden="true"><path d="${paths[name]}"/></svg>`;
const iconButton = (name, label, action = name) =>
  `<button class="square" title="${label}" aria-label="${label}" data-action="${action}">${icon(name)}</button>`;
function segments(group, options, current, icons = false) {
  return `<div class="segments" role="group" aria-label="${group}">${options
    .map(
      (option) =>
        `<button data-group="${group}" data-value="${option}" aria-pressed="${option === current}"
      ${icons ? 'aria-label="' + option + ' mode" title="' + option + ' mode"' : ''}>
      ${icons ? icon(option === 'Light' ? 'sun' : 'moon') : option}</button>`,
    )
    .join('')}</div>`;
}
const toggle = (label, checked = true, name = '') =>
  `<label class="inline"><input name="${name}" role="switch" type="checkbox" ${checked ? 'checked' : ''}>${label}</label>`;
const cell = (title, content) =>
  `<div class="cell"><h3>${title}</h3><div class="row">${content}</div></div>`;
const field = (label, control) => `<div class="line"><span>${label}</span>${control}</div>`;
const hotkey = () =>
  '<button data-action="record" class="recorder" aria-label="Record hotkey"><kbd>Right ⌘</kbd></button>';
const microphones = ['MacBook Pro Microphone', 'Studio Display Microphone', 'AirPods Pro'];
const models = [
  { name: 'Parakeet V3', size: '600 MB', speed: 'Very fast', accuracy: 'High accuracy', progress: 100 },
  { name: 'Whisper Small', size: '466 MB', speed: 'Fast', accuracy: 'Balanced', progress: 100 },
  {
    name: 'Whisper Large V3',
    size: '3.1 GB',
    speed: 'Moderate',
    accuracy: 'Highest accuracy',
    progress: 0,
  },
];
const entries = [
  ['10:42 AM', '0:08', 'Let’s move the design review to Thursday afternoon.'],
  ['10:18 AM', '0:12', 'I’ve added a few notes to the latest draft. Can you take a look?'],
  ['9:54 AM', '0:05', 'Remind me to pick up coffee on the way home.'],
];
function select(type) {
  const values =
    type === 'Microphone' ? microphones : models.filter((m) => m.progress === 100).map((m) => m.name);
  return `<select aria-label="${type}" data-type="${type}">${values.map((v) => '<option>' + v + '</option>').join('')}</select>`;
}
function wave(count) {
  return `<span class="wave" role="img" aria-label="Simulated audio waveform">${Array.from(
    { length: count },
    (_, i) => {
      const height = 14 + 80 * Math.abs(Math.sin(i * 0.32) * Math.cos(i * 0.83));
      return `<i style="height:${height}%;animation-delay:-${(i * 0.371) % 1}s"></i>`;
    },
  ).join('')}</span>`;
}
function historyRows(count = 3, rows = entries) {
  return rows
    .slice(0, count)
    .map(
      ([time, duration, phrase], i) =>
        `<div class="history-row" data-entry="${i}"><div><small>${time} · ${duration}</small><p>${phrase}</p></div>
    <div class="actions">${iconButton('copy', 'Copy transcript')}${iconButton('play', 'Replay preview')}${iconButton('retry', 'Re-transcribe', 'transcribe')}</div></div>`,
    )
    .join('');
}
function modelCards() {
  return models
    .map(
      (m, i) => `<div class="model" data-index="${i}">
    <div><strong>${m.name}</strong> <small>${m.size}</small>
    <div class="tags"><span>${m.speed}</span><span>${m.accuracy}</span></div></div>
    <div class="model-action"></div></div>`,
    )
    .join('');
}
const stages = ['Listening', 'Transcribing', 'Done', 'Error'];

const styles = ['Encoche', 'Capsule'];
// Reference artboard: 240 × 135. The bezel ends at y=60, the chin at y=77.
// The hardware stays fixed. Only the two side areas can contain HUD controls.
const displayFrame = `<svg class="display-frame" viewBox="0 0 240 135" preserveAspectRatio="none" aria-hidden="true">
  <defs>
    <radialGradient id="lens">
      <stop stop-color="#151a22"/>
      <stop offset=".48" stop-color="#090c11"/>
      <stop offset=".78" stop-color="#191a1c"/>
      <stop offset="1" stop-color="#0b0c0d"/>
    </radialGradient>
  </defs>
  <path fill="#ffffff59" d="M0 60H240V77H0Z"/>
  <path fill="#17171a" d="M0 50H240V53H0Z"/>
  <path fill="#000" d="M0 51H240V60H186
    C183.9 60 183 60.9 183 63V71
    C183 75 181 77 177 77H63
    C59 77 57 75 57 71V63
    C57 60.9 56.1 60 54 60H0Z"/>
  <circle cx="120" cy="68.5" r="3.15" fill="url(#lens)"/>
  <circle cx="119.3" cy="67.8" r=".48" fill="#627795" opacity=".32"/>
</svg>`;

const notchMark = `<svg class="notch-mark" aria-hidden="true" style="fill:#ff7738;stroke:none" viewBox="0 0 80 80"><path fill-rule="evenodd" d="M1 22Q20 24 33 34V27a20 20 0 0 1 39-6l8 5-9 5Q67 65 34 65L12 75l8-17Q7 49 1 22ZM53 22a4.5 4.5 0 1 0 9 0 4.5 4.5 0 1 0-9 0ZM15 34Q27 56 50 50Q35 40 15 34Z"/></svg>`;

function hudStatus(stage) {
  switch (stage) {
    case 'Listening':
      return wave(11);
    case 'Transcribing':
      return '<span class="spinner"></span>';
    case 'Done':
      return icon('check');
    case 'Error':
      return icon('error');
  }
}
function hud(style) {
  const notch = style === 'Encoche';
  return `${notch ? displayFrame : ''}<button class="hud" data-action="stop" data-style="${style}"
    aria-label="${style} · Listening · Stop dictation" title="Stop dictation">
    ${notch ? notchMark : ''}<span class="hud-status">${hudStatus('Listening')}</span></button>`;
}

function stylePicker(current) {
  return `<div class="styles" role="group" aria-label="HUD style">${styles
    .map(
      (style) =>
        `<div class="choice">
      <div class="screen ${style.toLowerCase()}">${hud(style)}</div>
      <button class="style-label" data-group="HUD style" data-value="${style}"
        aria-pressed="${style === current}">${style}</button>
    </div>`,
    )
    .join('')}</div>`;
}

function shortcutLabel(e) {
  const symbols = { Meta: '⌘', Control: '⌃', Shift: '⇧', Alt: '⌥', ' ': 'Space' };
  const key = symbols[e.key] || e.key.toUpperCase();
  const mods = ['Control', 'Alt', 'Shift', 'Meta'].filter((m) => m !== e.key && e.getModifierState(m));
  if (!mods.length && [1, 2].includes(e.location) && symbols[e.key]) {
    return (e.location === 2 ? 'Right ' : 'Left ') + key;
  } else return [...mods.map((m) => symbols[m]), key].join(' ');
}

// Also expose the classic-script components to the Vite entry point.
// The standalone design system still works from file://.
const sharedUI = {
  displayFrame,
  notchMark,
  wave,
  icon,
  iconButton,
  segments,
  toggle,
  field,
  hotkey,
  models,
  modelCards,
  historyRows,
  shortcutLabel,
  styles,
};
Object.assign(globalThis, { SottoUI: sharedUI });
