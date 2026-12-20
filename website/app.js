const SCENARIOS = {
  whatsapp: {
    mode: 'drive · Live (Gemini 4 Live)',
    latency: 'UIA match 3.1 ms',
    lines: [
      { tag: 'YOU', cls: 'user', text: 'Open WhatsApp and search for Raj' },
      { tag: 'ACT', cls: 'cmd', text: 'open "WhatsApp"  ->  AppsFolder UWP activated' },
      { tag: 'UIA', cls: 'ok', text: 'Matched [field "Search"] directly (0 vision calls)' },
      { tag: 'ACT', cls: 'cmd', text: 'click @Search  ->  type "Raj"  ->  press enter' },
      { tag: 'SAY', cls: 'ok', text: 'Opened Raj\'s chat on WhatsApp.' }
    ]
  },
  guide: {
    mode: 'guide · Direct2D Click-Through Overlay',
    latency: 'WDA_NONE · Password Masked',
    lines: [
      { tag: 'YOU', cls: 'user', text: 'Where do I turn off startup apps?' },
      { tag: 'INK', cls: 'cmd', text: 'arrow 420 680 -> 910 310 "Settings"' },
      { tag: 'INK', cls: 'cmd', text: 'step 1 @Apps "Click Apps"' },
      { tag: 'INK', cls: 'cmd', text: 'step 2 @Startup "Toggle off here"' },
      { tag: 'CARD', cls: 'ok', text: 'Overlay fades out automatically after 6 s (Esc clears).' }
    ]
  },
  typed: {
    mode: 'drive · Typed (Gemini 3.5 Flash Lite)',
    latency: '500 RPD Free Tier · Auto-Hide Bar',
    lines: [
      { tag: 'YOU', cls: 'user', text: 'Open YouTube and search lo-fi beats' },
      { tag: 'UI', cls: '', text: 'Victor bar tucked away so keys hit browser cleanly' },
      { tag: 'ACT', cls: 'cmd', text: 'open "https://www.youtube.com"  ->  wait 800' },
      { tag: 'ACT', cls: 'cmd', text: 'click @Search  ->  type "lo-fi beats"  ->  press enter' },
      { tag: 'DONE', cls: 'ok', text: 'Playing results; bar restored silently.' }
    ]
  },
  stop: {
    mode: 'safety · Hardware Killswitch & Pill',
    latency: 'WH_KEYBOARD_LL Hook · 0.5 s Guard',
    lines: [
      { tag: 'GATE', cls: 'user', text: 'Blocked shortcut detected: press alt+f4' },
      { tag: 'PILL', cls: 'cmd', text: 'ConfirmPill shown (no focus steal, 0.5 s lock active)' },
      { tag: 'USER', cls: 'user', text: 'Pressed Esc twice (hardware hook)' },
      { tag: 'STOP', cls: 'ok', text: 'Queue cleared. Held modifiers & mouse released.' },
      { tag: 'STATE', cls: '', text: 'Listening (idle).' }
    ]
  }
};

function renderScenario(key) {
  const s = SCENARIOS[key];
  const body = document.getElementById('console-body');
  const modeEl = document.getElementById('console-mode');
  const latEl = document.getElementById('console-latency');
  if (!s || !body) return;

  modeEl.textContent = s.mode;
  latEl.textContent = s.latency;
  body.innerHTML = '';

  s.lines.forEach((item) => {
    const row = document.createElement('div');
    row.className = 'log-line';

    const tag = document.createElement('span');
    tag.className = `log-tag ${item.cls}`;
    tag.textContent = `[${item.tag}]`;

    const msg = document.createElement('span');
    msg.textContent = item.text;

    row.appendChild(tag);
    row.appendChild(msg);
    body.appendChild(row);
  });
}

document.querySelectorAll('.preset-btn').forEach((btn) => {
  btn.addEventListener('click', () => {
    document.querySelectorAll('.preset-btn').forEach((b) => b.classList.remove('active'));
    btn.classList.add('active');
    renderScenario(btn.dataset.scenario);
  });
});

document.querySelectorAll('.tab-btn').forEach((btn) => {
  btn.addEventListener('click', () => {
    const target = btn.dataset.tab;
    document.querySelectorAll('.tab-btn').forEach((b) => b.classList.remove('active'));
    document.querySelectorAll('.tab-panel').forEach((p) => p.classList.remove('active'));
    btn.classList.add('active');
    const panel = document.getElementById(`tab-${target}`);
    if (panel) panel.classList.add('active');
  });
});

const copyBtn = document.getElementById('copy-sha');
if (copyBtn) {
  copyBtn.addEventListener('click', async () => {
    const sha = copyBtn.dataset.sha;
    try {
      await navigator.clipboard.writeText(sha);
      copyBtn.textContent = 'Copied SHA-256';
      setTimeout(() => {
        copyBtn.textContent = 'Copy SHA-256';
      }, 1800);
    } catch {
      copyBtn.textContent = sha.slice(0, 12) + '...';
    }
  });
}

const osNote = document.getElementById('os-note');
if (osNote) {
  const ua = (navigator.userAgent || '').toLowerCase();
  if (!ua.includes('windows')) {
    osNote.textContent = 'Note: You are browsing from a non-Windows device — the download below is for Windows 10 / 11 (x64).';
  } else {
    osNote.textContent = 'Windows x64 detected — ready to download and run (no Python or Git needed).';
  }
}

renderScenario('whatsapp');
