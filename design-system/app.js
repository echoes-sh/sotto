const $ = (selector) => document.querySelector(selector);
const all = (selector) => [...document.querySelectorAll(selector)];
const state = {
  Microphone: microphones[0],
  Model: models[0].name,
  shortcut: 'Right ⌘',
  theme: 'Dark',
  style: 'Capsule',
};
const shortcuts = () => field('Hold to dictate', hotkey()) + field('Input device', select('Microphone'));
const pages = {
  History: ['history', () => historyRows()],
  Models: ['models', modelCards],
  'Hotkeys & Audio': ['keys', shortcuts],
  Dictionary: [
    'dictionary',
    () =>
      `<form><input aria-label="Custom word" placeholder="Add a word" required maxlength="60"><button class="primary">Add</button></form><ul></ul>`,
  ],
  Settings: [
    'settings',
    () =>
      field('Appearance', themeControl()) +
      field('Dictation HUD', segments('HUD style', styles, state.style)) +
      field('Auto-paste', toggle('Paste after dictation', preferences.paste)) +
      field('Startup', toggle('Launch at login', preferences.launch)),
  ],
};
const preferences = { paste: true, launch: false };
const words = new Set(['Sotto', 'Parakeet']);
const themeControl = () => segments('Appearance', ['Light', 'Dark'], state.theme, true);
const panel = (content) => '<div class="panel">' + content + '</div>';
const banner = () =>
  `<div class="banner">${icon('error')}<span>Model download interrupted.</span><button data-action="retry">Retry</button></div>`;
const sections = [
  ['hud', 'Dictation HUD', stylePicker(state.style), segments('HUD state', stages, 'Listening')],
  [
    'controls',
    'Controls',
    `<div class="grid panel">
    ${cell('Buttons', ['Primary', 'Secondary', 'Ghost', 'Danger'].map((label) => `<button class="${label.toLowerCase()}" data-action="demo">${label}</button>`).join(''))}
    ${cell('Icon buttons', iconButton('mic', 'Toggle microphone') + iconButton('copy', 'Copy sample') + iconButton('trash', 'Delete example') + iconButton('more', 'More options'))}
    ${cell('Switches', toggle('On') + toggle('Off', false) + '<label class="inline"><input type="checkbox" role="switch" disabled>Disabled</label>')}
    ${cell('Segmented control', segments('Quality', ['Fast', 'Balanced', 'Accurate'], 'Balanced'))}
    ${cell('Select', select('Microphone'))}
    ${cell('Slider', '<input type="range" aria-label="Volume" value="65"><output>65%</output>')}
  </div>`,
  ],
  [
    'keys',
    'Hotkeys',
    `<div class="panel grid">${cell('Keycaps', '<kbd>⌘</kbd><kbd>⇧</kbd><kbd>⌥</kbd><kbd>Space</kbd><kbd>Right ⌘</kbd>')}${cell('Hotkey recorder', hotkey() + '<small>Click to record</small>')}</div>`,
  ],
  [
    'audio',
    'Audio',
    `<div class="panel grid">${cell('Live waveform', wave(54))}${cell('Input level', '<meter aria-label="Input level" min="0" max="100" value="61"></meter><output>−18 dB</output>')}</div>`,
  ],
  ['models', 'Local models', panel(modelCards())],
  ['history', 'History', panel(historyRows())],
  [
    'feedback',
    'Permissions & feedback',
    panel(
      `<div class="permissions">${['Mic', 'Accessibility'].map((name, i) => `<button data-action="permission" aria-pressed="${!i}">${name} · ${i ? 'Required' : 'Granted'}</button>`).join('')}</div>${banner()}`,
    ),
  ],
  [
    'menu',
    'Menu bar popover',
    `<div class="desktop preview"><div class="glass popover">
    <div class="line"><strong>Sotto</strong><span class="ready">● Ready</span></div>
    ${field('Mic', select('Microphone'))}${field('Model', select('Model'))}
    <h3>Recent dictations</h3>${historyRows(2)}</div></div>`,
  ],
  [
    'window',
    'Main window',
    `<div class="desktop preview"><div class="glass window">
    <div class="rail"><div class="lights"><i></i><i></i><i></i></div>
    ${Object.entries(pages)
      .map(([name, [symbol]]) => `<button data-page="${name}">${icon(symbol)}${name}</button>`)
      .join('')}</div>
    <div class="pane"></div></div></div>`,
  ],
  ['tokens', 'Design tokens', '<div class="panel palette"></div>'],
];
const groups = { hud: 'Components', menu: 'App previews', tokens: 'Foundations' };
$('nav').innerHTML = sections
  .map(
    ([id, label]) =>
      (groups[id] ? `<h3>${groups[id]}</h3>` : '') +
      `<a href="#${id}">${icon(id)}${id === 'feedback' ? 'Feedback' : label}</a>`,
  )
  .join('');
$('#theme').innerHTML = themeControl();
$('#sections').innerHTML = sections
  .map(
    ([id, label, body, tools]) =>
      `<section id="${id}"><div class="heading"><h2>${label}</h2>${tools || ''}</div>${body}</section>`,
  )
  .join('');

function palette() {
  const values = getComputedStyle(document.documentElement);
  $('.palette').innerHTML = [
    'canvas',
    'sidebar',
    'surface',
    'raised',
    'selected',
    'text',
    'muted',
    'accent',
    'danger',
    'success',
    'border',
    'edge',
    'small',
    'medium',
    'large',
    'body',
    'heading',
    'title',
    'fast',
    'ease',
    'shadow',
    'floating',
  ]
    .map((key) => {
      const value = values.getPropertyValue('--' + key).trim();
      return `<button data-action="token" title="Copy var(--${key})">
      ${CSS.supports('color', value) ? `<i style="background:${value}"></i>` : ''}
      <span>--${key}</span><small>${value}</small></button>`;
    })
    .join('');
}
function sync() {
  all('select').forEach((el) => (el.value = state[el.dataset.type]));
  all('.recorder:not(.recording) kbd').forEach((k) => (k.textContent = state.shortcut));
  all('.model').forEach((card) => {
    const m = models[card.dataset.index];
    const active = m.name === state.Model;
    card.classList.toggle('active', active);
    card.querySelector('.model-action').innerHTML = active
      ? `<span class="ready">${icon('check')} Active</span>`
      : m.progress === 100
        ? '<button data-action="activate">Use model</button>'
        : m.progress
          ? `<progress aria-label="Download" value="${m.progress}" max="100"></progress> ${m.progress}%`
          : `<button data-action="download">${icon('download')}Download</button>`;
  });
}
function renderWords() {
  $('.pane ul').replaceChildren(
    ...Array.from(words, (word) => {
      const li = document.createElement('li');
      li.innerHTML = iconButton('trash', 'Remove word', 'remove');
      li.prepend(word);
      return li;
    }),
  );
}
function page(name) {
  all('[data-page]').forEach((b) => b.setAttribute('aria-pressed', b.dataset.page === name));
  $('.pane').innerHTML = '<h2>' + name + '</h2>' + pages[name][1]();
  if (name === 'Dictionary') renderWords();
  sync();
}
function pressed(group, value) {
  all('[data-group]')
    .filter((b) => b.dataset.group === group)
    .forEach((b) => b.setAttribute('aria-pressed', b.dataset.value === value));
}
let pending;
function stage(name) {
  clearTimeout(pending);
  pressed('HUD state', name);
  const listening = name === 'Listening';
  all('.screen .hud').forEach((button) => {
    button.dataset.action = listening ? 'stop' : 'listen';
    button.title = listening ? 'Stop dictation' : 'Restart dictation';
    button.setAttribute('aria-label', [button.dataset.style, name, button.title].join(' · '));
    button.querySelector('.hud-status').innerHTML = hudStatus(name);
  });
}
let noticeTimer;
function notify(message) {
  clearTimeout(noticeTimer);
  $('#notice').textContent = message;
  noticeTimer = setTimeout(() => ($('#notice').textContent = ''), 1800);
}
async function copy(value) {
  try {
    await navigator.clipboard.writeText(value);
    notify('Copied');
  } catch {
    window.prompt('Copy with ⌘C', value);
  }
}
function download(model) {
  model.progress = 1;
  sync();
  const timer = setInterval(() => {
    model.progress = Math.min(100, model.progress + 3);
    if (model.progress === 100) {
      clearInterval(timer);
      $('[data-type=Model]').add(new Option(model.name));
      notify('Demo download complete');
    }
    sync();
  }, 150);
}
let recorder, candidate;
function finishRecording() {
  if (!recorder) return;
  recorder.classList.remove('recording');
  recorder = null;
  candidate = null;
  sync();
}
document.addEventListener('keydown', (e) => {
  if (!recorder) return;
  if (e.key === 'Tab') return finishRecording();
  e.preventDefault();
  if (e.repeat) return;
  if (e.key === 'Escape') return finishRecording();
  candidate = shortcutLabel(e);
  // Wait for release so a lone modifier and a chord both work.
  recorder.firstChild.textContent = candidate;
  if (['Control', 'Alt', 'Shift', 'Meta'].includes(e.key)) return;
  state.shortcut = candidate;
  finishRecording();
});
document.addEventListener('keyup', (e) => {
  if (!recorder || !candidate) return;
  e.preventDefault();
  state.shortcut = candidate;
  finishRecording();
});
window.addEventListener('blur', finishRecording);
document.addEventListener('focusout', (e) => {
  if (e.target === recorder) finishRecording();
});
document.addEventListener('submit', (e) => {
  e.preventDefault();
  const input = e.target.querySelector('input');
  if (input.value.trim()) words.add(input.value.trim());
  input.value = '';
  renderWords();
});
document.addEventListener('change', ({ target: t }) => {
  if (t.matches('select')) {
    state[t.dataset.type] = t.value;
    sync();
  }
  if (t.matches('#controls [role=switch]')) t.nextSibling.textContent = t.checked ? 'On' : 'Off';
  if (t.matches('.pane [role=switch]'))
    preferences[t.closest('.line').firstChild.textContent === 'Startup' ? 'launch' : 'paste'] =
      t.checked;
});
function slider() {
  const input = $('[type=range]');
  input.nextSibling.textContent = input.value + '%';
  input.style.setProperty('--level', input.value + '%');
}
$('[type=range]').oninput = slider;
document.addEventListener('click', (e) => {
  const b = e.target.closest('button');
  if (recorder && recorder !== b) finishRecording();
  if (!b) return;
  const { group, value, action, page: destination } = b.dataset;
  if (destination) return page(destination);
  if (group) pressed(group, value);
  if (group === 'Appearance') {
    state.theme = value;
    document.documentElement.dataset.theme = value.toLowerCase();
    palette();
  }
  if (group === 'HUD state') stage(value);
  if (group === 'HUD style') state.style = value;
  if (b.dataset.style && state.style !== b.dataset.style) {
    state.style = b.dataset.style;
    pressed('HUD style', state.style);
    return;
  }
  const card = b.closest('.model'),
    row = b.closest('[data-entry]');
  const phrase = entries[row?.dataset.entry ?? 0][2];
  switch (action) {
    case 'stop':
      stage('Transcribing');
      pending = setTimeout(() => stage('Done'), 1600);
      break;
    case 'listen':
      stage('Listening');
      break;
    case 'token':
      copy('var(' + b.querySelector('span').textContent + ')');
      break;
    case 'copy':
      copy(phrase);
      break;
    case 'record':
      b.focus();
      recorder = b;
      b.classList.add('recording');
      b.firstChild.textContent = 'Press a key…';
      break;
    case 'activate':
      state.Model = models[card.dataset.index].name;
      sync();
      break;
    case 'download':
      download(models[card.dataset.index]);
      break;
    case 'permission': {
      const granted = b.getAttribute('aria-pressed') !== 'true';
      b.setAttribute('aria-pressed', granted);
      b.textContent = b.textContent.split(' · ')[0] + ' · ' + (granted ? 'Granted' : 'Required');
      break;
    }
    case 'retry': {
      const parent = b.parentElement;
      parent.innerHTML = '<span class="spinner"></span>Retrying…';
      setTimeout(() => (parent.innerHTML = icon('check') + 'Download resumed'), 1100);
      setTimeout(() => (parent.outerHTML = banner()), 3300);
      break;
    }
    case 'play': {
      const voice = window.speechSynthesis
        ?.getVoices()
        .find((v) => v.localService && v.lang.startsWith('en'));
      if (voice) {
        speechSynthesis.cancel();
        const utterance = new SpeechSynthesisUtterance(phrase);
        utterance.voice = voice;
        speechSynthesis.speak(utterance);
        notify('Local voice preview');
      } else notify('No local English voice available');
      break;
    }
    case 'transcribe':
      b.disabled = true;
      b.innerHTML = '<span class="spinner"></span>';
      setTimeout(() => {
        b.disabled = false;
        b.innerHTML = icon('retry');
        notify('Preview complete · ' + state.Model);
      }, 1500);
      break;
    case 'remove':
      words.delete(b.parentElement.firstChild.textContent);
      renderWords();
      break;
    case 'mic':
      b.setAttribute('aria-pressed', b.getAttribute('aria-pressed') !== 'true');
      break;
    default:
      if (action) notify((b.title || b.textContent) + ' clicked');
  }
});
function highlight() {
  const visible = all('section').filter((s) => s.getBoundingClientRect().top <= 112);
  const id =
    window.innerHeight + scrollY >= document.documentElement.scrollHeight - 2
      ? 'tokens'
      : visible.at(-1)?.id || 'hud';
  all('nav a').forEach((a) =>
    a.setAttribute('aria-current', a.hash === '#' + id ? 'location' : 'false'),
  );
}
window.addEventListener('scroll', highlight, { passive: true });
if (!matchMedia('(prefers-reduced-motion: reduce)').matches)
  setInterval(() => {
    const meter = $('meter');
    if (meter.getBoundingClientRect().bottom < 0 || meter.getBoundingClientRect().top > innerHeight)
      return;
    meter.value = 35 + Math.random() * 51;
    meter.nextSibling.textContent = '−' + Math.round((100 - meter.value) * 0.48) + ' dB';
  }, 240);
page('History');
slider();
palette();
highlight();
landscape();
