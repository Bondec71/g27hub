'use strict';

/* =========================================================================
   G27 Hub — cockpit UI controller (vanilla ES2017+, no dependencies)
   ========================================================================= */

const $ = (sel, root = document) => root.querySelector(sel);
const $$ = (sel, root = document) => Array.from(root.querySelectorAll(sel));

const S = {
  state: null,
  tel: {
    connected: false, mode: 'none', pid: '', steer: 0, angle_deg: 0,
    range: 900, pedals: { gas: 0, brake: 0, clutch: 0 }, buttons: [], hat: 8,
  },
  view: 'overview',
  offline: false,
  targetAngle: 0,
  displayAngle: 0,
  gaugeRange: -1,
  profilesSig: '',
  diagSig: '',
  // slider debounce state
  rangeTimer: null, rangePending: null,
  gainTimer: null, gainPending: null,
  acTimer: null, acPending: null,
  // test bench
  testStrength: 50,
  testDuration: 500,
  testRunning: false,
  testLabel: '',
  testLog: [],
  // modal state
  modalOpts: null,
  modalBusy: false,
  pollStateTimer: null,
};

const VIEW_META = {
  overview: { kicker: 'ЦЕНТР УПРАВЛЕНИЯ', title: 'Кокпит', sub: 'Живая телеметрия и состояние вашего Logitech G27' },
  wheel: { kicker: 'НАСТРОЙКИ РУЛЯ', title: 'Руль и FFB', sub: 'Диапазон поворота, автоцентр, усиление и светодиоды G27' },
  test: { kicker: 'ПРОВЕРКА ЖЕЛЕЗА', title: 'Тест-стенд', sub: 'Безопасная проверка моторов обратной связи и отклика руля' },
  profiles: { kicker: 'ПРЕСЕТЫ', title: 'Профили', sub: 'Быстрые переключения под дисциплину или игру' },
  diag: { kicker: 'СИСТЕМА', title: 'Диагностика', sub: 'FFB-драйвер, DirectInput, HVCI и журнал g27ffb' },
};

const HAT_NAMES = ['Север', 'С–В', 'Восток', 'Ю–В', 'Юг', 'Ю–З', 'Запад', 'С–З', 'Центр'];
const HAT_CELLS = {
  0: [0], 1: [0, 2], 2: [2], 3: [2, 4], 4: [4], 5: [4, 6], 6: [6], 7: [6, 0],
};

/* ------------------------------- helpers ------------------------------- */

function setText(sel, text) {
  const el = typeof sel === 'string' ? $(sel) : sel;
  if (el && el.textContent !== text) el.textContent = text;
}

function fmtAngle(v) {
  if (typeof v !== 'number' || !isFinite(v)) return '—';
  const a = Math.abs(v);
  if (a < 0.05) return '0.0°';
  return `${v > 0 ? '+' : '−'}${a.toFixed(1)}°`;
}

function clamp(v, a, b) { return Math.max(a, Math.min(b, v)); }

function esc(s) {
  return String(s ?? '').replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
}

function updateFill(input) {
  if (!input) return;
  const min = Number(input.min) || 0, max = Number(input.max) || 100;
  const p = max > min ? ((Number(input.value) - min) / (max - min)) * 100 : 0;
  input.style.setProperty('--p', `${clamp(p, 0, 100)}%`);
}

function setClass(el, name, on) {
  if (!el) return;
  el.classList.toggle(name, !!on);
}

/* ------------------------------- toasts -------------------------------- */

function toast(message, type = 'ok') {
  const cont = $('#toasts');
  if (!cont) return;
  const el = document.createElement('div');
  el.className = `toast ${type}`;
  const ico = document.createElement('span');
  ico.className = 't-ico';
  ico.textContent = type === 'ok' ? '✓' : type === 'err' ? '!' : 'i';
  const tx = document.createElement('div');
  tx.textContent = message;
  el.append(ico, tx);
  cont.appendChild(el);
  setTimeout(() => {
    el.classList.add('out');
    setTimeout(() => el.remove(), 250);
  }, type === 'err' ? 5600 : 4200);
}

/* ------------------------------- modal --------------------------------- */

function openModal(opts) {
  S.modalOpts = opts;
  const modal = $('#modal');
  const card = $('.modal-card', modal);
  const confirm = $('#modal-confirm');
  const cancel = $('#modal-cancel');
  modal.classList.remove('hidden');
  card.classList.toggle('danger', !!opts.danger);
  $('#modal-icon').textContent = opts.danger ? '!' : '↻';
  $('#modal-title').textContent = opts.title;
  $('#modal-body').textContent = opts.body;
  confirm.textContent = opts.confirmText || 'Подтвердить';
  confirm.className = `btn ${opts.danger ? 'danger' : 'primary'}`;
  confirm.disabled = false;
  S.modalBusy = false;
  confirm.onclick = async () => {
    if (S.modalBusy) return;
    S.modalBusy = true;
    confirm.classList.add('loading');
    confirm.disabled = true;
    cancel.disabled = true;
    try {
      await opts.onConfirm();
    } catch (e) {
      toast(String(e), 'err');
    } finally {
      S.modalBusy = false;
      confirm.classList.remove('loading');
      confirm.disabled = false;
      cancel.disabled = false;
      closeModal();
    }
  };
  setTimeout(() => cancel.focus(), 30);
}

function closeModal() {
  if (S.modalBusy) return;
  const modal = $('#modal');
  if (modal) modal.classList.add('hidden');
  S.modalOpts = null;
}

/* -------------------------------- API ---------------------------------- */

async function getJSON(url) {
  const res = await fetch(url, { cache: 'no-store' });
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  return res.json();
}

async function callAction(action, value, opts = {}) {
  if (S.offline) {
    // still try — backend may have come back
  }
  let data;
  try {
    const res = await fetch('/api/action', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ action, value }),
    });
    data = await res.json();
  } catch (e) {
    if (!S.offline) { S.offline = true; }
    if (!opts.quiet) toast('Нет связи с G27 Hub. Приложение ещё запущено?', 'err');
    return { ok: false, error: 'Нет связи с G27 Hub' };
  }
  S.offline = false;
  if (data && data.state) {
    S.state = data.state;
    renderState();
  } else if (data && data.ok) {
    refreshState(true);
  }
  if (data && data.ok) {
    if (!opts.quiet) toast(data.message || 'Готово', 'ok');
  } else if (data) {
    toast(data.error || 'Не удалось выполнить действие', 'err');
  }
  return data || { ok: false, error: 'Пустой ответ' };
}

async function refreshState(silent = false) {
  try {
    const st = await getJSON('/api/state');
    S.state = st;
    if (S.offline) {
      S.offline = false;
      toast('Связь с G27 Hub восстановлена', 'ok');
    }
    renderState();
  } catch (e) {
    if (!S.offline) {
      S.offline = true;
      if (!silent) toast('G27 Hub не отвечает. Проверьте, что приложение запущено.', 'err');
      renderStatus();
    }
  }
}

/* ---------------------- state & settings rendering --------------------- */

function renderGaugeTicks(range) {
  const g = $('#gauge-ticks');
  if (!g) return;
  const half = Math.max(40, Number(range) || 900) / 2;
  const cx = 230, cy = 230, steps = 12;
  let html = '';
  for (let i = 0; i <= steps; i++) {
    const frac = i / steps;
    const deg = -135 + 270 * frac;
    const a = deg * Math.PI / 180;
    const major = i % 3 === 0;
    const r1 = major ? 194 : 199, r2 = 208;
    const x1 = cx + r1 * Math.sin(a), y1 = cy - r1 * Math.cos(a);
    const x2 = cx + r2 * Math.sin(a), y2 = cy - r2 * Math.cos(a);
    html += `<line x1="${x1.toFixed(1)}" y1="${y1.toFixed(1)}" x2="${x2.toFixed(1)}" y2="${y2.toFixed(1)}" class="${major ? 'major' : ''}"/>`;
    if (i === 0 || i === 6 || i === 12) {
      const val = -half + half * 2 * frac;
      const rl = 176;
      const xt = cx + rl * Math.sin(a), yt = cy - rl * Math.cos(a);
      const rv = Math.round(val);
      const label = rv === 0 ? '0' : (rv > 0 ? '+' : '−') + Math.abs(rv);
      html += `<text x="${xt.toFixed(1)}" y="${yt.toFixed(1)}" class="${rv === 0 ? 'center' : ''}">${label}</text>`;
    }
  }
  g.innerHTML = html;
  S.gaugeRange = Number(range);
}

function renderSettings() {
  const st = S.state;
  if (!st) return;
  const s = st.settings || {};
  const rangeSlider = $('#range-slider');
  const gainSlider = $('#gain-slider');
  const acSlider = $('#autocenter-slider');

  if (S.rangePending == null && document.activeElement !== rangeSlider) {
    rangeSlider.value = s.range;
  }
  updateFill(rangeSlider);
  setText('#range-value', String(s.range));
  $$('#range-presets .chip').forEach(b => b.classList.toggle('active', Number(b.dataset.range) === Number(s.range)));
  setText('#hero-range', `${s.range}°`);
  setText('#stat-range', `${s.range}°`);
  setText('#stat-meta-range', `${s.range}°`);

  if (S.gainPending == null && document.activeElement !== gainSlider) gainSlider.value = s.gain;
  updateFill(gainSlider);
  setText('#gain-value', `${s.gain}%`);
  setText('#stat-gain', `${s.gain}%`);

  if (S.acPending == null && document.activeElement !== acSlider) acSlider.value = s.autocenter;
  updateFill(acSlider);
  setText('#autocenter-value', s.autocenter > 0 ? `${s.autocenter}%` : 'Выкл');

  const inv = $('#invert-toggle');
  if (document.activeElement !== inv) inv.checked = !!s.invert;
  $$('#log-seg button').forEach(b => b.classList.toggle('active', Number(b.dataset.log) === Number(s.log_level)));
  setText('#log-value', String(s.log_level));

  const mask = Number(s.leds) || 0;
  $$('#led-row .led-btn').forEach((b, i) => b.classList.toggle('on', !!(mask & (1 << i))));
  setText('#led-count', `${[0,1,2,3,4].filter(i => mask & (1 << i)).length} / 5`);

  const aw = $('#autowatch-toggle');
  if (document.activeElement !== aw) aw.checked = !!st.auto_watch;

  if (S.gaugeRange !== Number(s.range)) renderGaugeTicks(s.range);
  setText('#angle-limit', `±${(Number(s.range) || 900) / 2}°`);

  const w = st.watcher || {};
  let note;
  if (w.process || w.startup) {
    note = `Штатный фоновый сторож Windows: автозапуск ${w.startup ? 'включён' : 'выключен'}, процесс ${w.process ? 'работает' : 'не найден'}. Встроенный автовозврат не дублирует его, пока сторож активен.`;
  } else if (st.auto_watch) {
    note = 'Встроенный автовозврат в Native активен, пока G27 Hub запущен.';
  } else {
    note = 'Автовозврат выключен — после переподключения руля верните Native-режим вручную.';
  }
  setText('#watcher-note', note);
}

function isNative() {
  return !!(S.tel && S.tel.connected && S.tel.mode === 'native');
}

function renderStatus() {
  const st = S.state;
  const tel = S.tel;
  const connected = !!tel.connected;
  const mode = connected ? tel.mode : 'none';
  const native = mode === 'native';
  const compat = mode === 'compat';
  const online = !S.offline;

  // Sidebar device card
  const sideDot = $('#side-dot');
  sideDot.className = 'status-dot ' + (!online ? 'bad' : native ? 'ok' : compat ? 'warn' : 'bad');
  setText('#side-status', !online ? 'G27 Hub не отвечает' : native ? 'Native · PID C29B' : compat ? 'Совместимость · C294' : 'Руль не найден');
  setText('#side-pid', connected ? `PID ${tel.pid || '—'}` : 'PID —');
  setText('#side-ver', connected && st && st.device_version ? `FW ${st.device_version}` : 'FW —');

  // Top pills
  const pc = $('#pill-conn');
  pc.className = 'pill ' + (!online ? 'bad' : connected ? 'ok' : 'bad') + (connected ? '' : ' pulse');
  setText('#pill-conn-text', !online ? 'НЕТ СВЯЗИ С HUB' : connected ? 'G27 ПОДКЛЮЧЁН' : 'ПОИСК РУЛЯ');
  const pm = $('#pill-mode');
  pm.className = 'pill pill-mode ' + (native ? 'ok' : compat ? 'warn' : 'bad');
  setText('#pill-mode-text', native ? 'NATIVE · C29B' : compat ? 'COMPAT · C294' : 'НЕТ СВЯЗИ');

  const dr = st && st.driver ? st.driver : null;
  const pf = $('#pill-ffb');
  if (dr) {
    const ffbOk = dr.registered && dr.clsid_ok && dr.dll64_ok && dr.dll32_ok;
    pf.className = 'pill ' + (ffbOk ? 'ok' : dr.registered ? 'warn' : 'bad');
    setText('#pill-ffb-text', ffbOk ? 'FFB ГОТОВ' : dr.registered ? 'FFB ТРЕБУЕТ ВНИМАНИЯ' : 'FFB НЕ УСТАНОВЛЕН');
  } else {
    pf.className = 'pill';
    setText('#pill-ffb-text', 'FFB —');
  }

  // Overview stat cards
  const sm = $('#stat-mode');
  sm.textContent = native ? 'Native' : compat ? 'Совместимость' : 'Нет связи';
  sm.className = 'stat-value ' + (native ? 'ok' : compat ? 'warn' : 'bad') + (sm.textContent.length > 10 ? ' compact' : '');
  setText('#stat-mode-sub', native
    ? `PID ${tel.pid} · прошивка ${st && st.device_version ? st.device_version : '—'}`
    : compat ? 'PID C294 · ограниченный режим 200°' : 'Проверьте USB и питание руля');

  if (dr) {
    const ffbOk = dr.registered && dr.clsid_ok && dr.dll64_ok && dr.dll32_ok;
    const sf = $('#stat-ffb');
    sf.textContent = ffbOk ? 'Зарегистрирован' : dr.registered ? 'Требует внимания' : 'Не установлен';
    sf.className = 'stat-value ' + (ffbOk ? 'ok' : dr.registered ? 'warn' : 'bad') + (sf.textContent.length > 10 ? ' compact' : '');
    setText('#stat-ffb-sub', ffbOk ? 'DirectInput · OEMForceFeedback' : 'Откройте «Диагностику»');
  }

  // Overview quick status list
  if (dr) {
    const ffbOk = dr.registered && dr.clsid_ok && dr.dll64_ok && dr.dll32_ok;
    setClass($('#sys-ffb-dot'), 'ok', ffbOk);
    setClass($('#sys-ffb-dot'), 'warn', !ffbOk && dr.registered);
    setClass($('#sys-ffb-dot'), 'bad', !dr.registered);
    setText('#sys-ffb-text', ffbOk ? 'Драйвер установлен · 64/32 бит' : dr.registered ? 'Регистрация неполная — проверьте диагностику' : 'Не установлен');
  }
  const w = st && st.watcher ? st.watcher : {};
  const watchOk = w.process || w.startup || (st && st.auto_watch);
  setClass($('#sys-watch-dot'), 'ok', !!watchOk);
  setClass($('#sys-watch-dot'), 'warn', !watchOk);
  setText('#sys-watch-text', w.process ? 'Фоновый сторож работает' : w.startup ? 'Автозапуск включён' : st && st.auto_watch ? 'Встроенный автовозврат активен' : 'Выключен');
  if (dr) {
    const hv = dr.hvci === 1;
    setClass($('#sys-hvci-dot'), 'ok', hv);
    setClass($('#sys-hvci-dot'), 'warn', !hv);
    setText('#sys-hvci-text', hv ? 'Включена · защита ядра активна' : dr.hvci > 1 ? 'Состояние недоступно' : 'Выключена');
  }
  const qn = $('#quick-native-text');
  if (qn) qn.textContent = compat ? 'Переключить в Native' : native ? 'Применить настройки руля' : 'Найти и переключить в Native';

  // view-specific test badge
  setText('#test-mode-badge', native ? 'Native' : compat ? 'Нужен Native' : 'Нет связи');
  const tb = $('#test-mode-badge');
  if (tb) tb.className = 'badge ' + (native ? 'ok' : compat ? 'amber' : '');
}

function renderState() {
  if (!S.state) return;
  renderSettings();
  renderProfiles();
  renderDiag();
  renderStatus();
  updateTestUi();
}

/* -------------------------- telemetry rendering ------------------------ */

function createButtons() {
  const grid = $('#buttons-grid');
  if (!grid) return;
  grid.innerHTML = '';
  for (let n = 1; n <= 23; n++) {
    const b = document.createElement('span');
    b.className = 'btn-key';
    b.dataset.btn = String(n);
    b.textContent = String(n);
    if (n === 19) {
      b.title = 'Кнопка 19 — задняя передача (R)';
    } else {
      b.title = `Кнопка ${n}`;
    }
    grid.appendChild(b);
  }
}

function applyTelemetry(tel) {
  if (!tel) return;
  S.tel = tel;
  const native = !!(tel.connected && tel.mode === 'native');
  const range = S.state && S.state.settings ? Number(S.state.settings.range) : Number(tel.range) || 900;
  const steer = native ? clamp(Number(tel.steer) || 0, -1, 1) : 0;
  S.targetAngle = native ? (Number(tel.angle_deg) || 0) : 0;

  const angleText = native ? fmtAngle(Number(tel.angle_deg) || 0) : '—';
  setText('#angle-big', angleText);
  setText('#test-angle', angleText);
  setText('#hero-raw', native
    ? `${clamp(Math.round((steer + 1) * 8192), 0, 16383)} / 16383`
    : '—');

  const prog = $('#gauge-progress');
  if (prog) {
    if (!native) {
      prog.style.opacity = '0';
    } else {
      prog.style.opacity = '1';
      const end = -135 + ((steer + 1) / 2) * 270;
      if (end <= -134.2) {
        prog.setAttribute('d', '');
      } else {
        const a = (-135) * Math.PI / 180, b = end * Math.PI / 180;
        const x1 = 230 + 214 * Math.sin(a), y1 = 230 - 214 * Math.cos(a);
        const x2 = 230 + 214 * Math.sin(b), y2 = 230 - 214 * Math.cos(b);
        const large = (end + 135) > 180 ? 1 : 0;
        prog.setAttribute('d', `M ${x1.toFixed(2)} ${y1.toFixed(2)} A 214 214 0 ${large} 1 ${x2.toFixed(2)} ${y2.toFixed(2)}`);
      }
    }
  }
  document.body.classList.toggle('disconnected', !native);

  // Pedals
  const p = tel.pedals || {};
  for (const key of ['gas', 'brake', 'clutch']) {
    const v = native ? clamp(Math.round(Number(p[key]) || 0), 0, 100) : 0;
    const fill = $(`#${key}-fill`);
    if (fill) fill.style.height = `${v}%`;
    setText(`#${key}-val`, `${v}%`);
  }

  // Buttons
  const pressed = new Set(native && Array.isArray(tel.buttons) ? tel.buttons.map(Number) : []);
  $$('#buttons-grid .btn-key').forEach(el => el.classList.toggle('on', pressed.has(Number(el.dataset.btn))));
  setText('#btn-count', `Нажато: ${pressed.size}`);

  // Hat switch
  const hat = native ? Number(tel.hat) : 8;
  const cells = $$('#hat-grid .hat-cell');
  const active = HAT_CELLS[hat] || [];
  cells.forEach(c => c.classList.toggle('on', active.includes(Number(c.dataset.hat))));
  setText('#hat-text', HAT_NAMES[hat] || 'Центр');

  // Test bench live meter
  const pos = native ? ((steer + 1) / 2) * 100 : 50;
  const dot = $('#test-meter-dot');
  if (dot) {
    dot.style.left = `${pos}%`;
    dot.style.opacity = native ? '1' : '.35';
  }
  const fill = $('#test-meter-fill');
  if (fill) {
    fill.style.left = `${Math.min(50, pos)}%`;
    fill.style.width = `${Math.abs(pos - 50)}%`;
    fill.style.opacity = native ? '.78' : '.25';
  }
  setText('#test-live-note', native
    ? `Угол ${fmtAngle(Number(tel.angle_deg) || 0)} · диапазон ${range}°`
    : tel.connected ? 'Native-режим не активен' : 'Руль не подключён');

  renderStatus();
}

function animate() {
  const rotor = $('#wheel-rotor');
  if (rotor) {
    const diff = S.targetAngle - S.displayAngle;
    if (Math.abs(diff) > 0.03) {
      S.displayAngle += diff * 0.22;
    } else {
      S.displayAngle = S.targetAngle;
    }
    rotor.setAttribute('transform', `rotate(${S.displayAngle.toFixed(2)} 230 230)`);
  }
  requestAnimationFrame(animate);
}

async function pollTelemetry() {
  try {
    const tel = await getJSON('/api/telemetry');
    if (S.offline) S.offline = false;
    applyTelemetry(tel);
  } catch (e) {
    if (!S.offline) {
      S.offline = true;
      S.tel = {
        connected: false, mode: 'none', pid: '', steer: 0, angle_deg: 0,
        range: 900, pedals: { gas: 0, brake: 0, clutch: 0 }, buttons: [], hat: 8,
      };
      applyTelemetry(S.tel);
    }
  }
  setTimeout(pollTelemetry, 50);
}

function pollState() {
  clearTimeout(S.pollStateTimer);
  S.pollStateTimer = setTimeout(async () => {
    if (!document.hidden) await refreshState(true);
    pollState();
  }, 3000);
}

/* ------------------------------ test bench ----------------------------- */

function updateTestUi() {
  const native = isNative();
  const running = S.testRunning;
  const dis = running || !native;
  for (const id of ['#test-left', '#test-right', '#test-auto']) {
    const b = $(id);
    if (b) b.disabled = dis;
  }
  const stop = $('#test-stop');
  if (stop) stop.disabled = !native;

  const dot = $('#test-dot');
  if (dot) {
    dot.className = 'status-dot ' + (running ? 'warn pulse' : native ? 'ok' : 'bad');
  }
  let status;
  if (running) status = `${S.testLabel || 'Импульс'}… (мотор работает)`;
  else if (!S.tel.connected) status = S.offline ? 'Нет связи с G27 Hub' : 'Руль не найден';
  else if (!native) status = 'Нужен Native-режим — переключите руль кнопкой «Native»';
  else status = 'Готов к проверке';
  setText('#test-status', status);
}

function renderTestLog() {
  const box = $('#test-log');
  if (!box) return;
  if (!S.testLog.length) {
    box.innerHTML = '<div class="test-log-empty">Пока не было тестов. Запустите импульс — результат появится здесь.</div>';
    return;
  }
  box.innerHTML = '';
  for (const item of S.testLog) {
    const row = document.createElement('div');
    row.className = 'test-log-row ' + (item.ok ? 'ok' : 'err');
    const name = document.createElement('span');
    name.className = 'tl-name';
    name.textContent = `${item.label} — ${item.message}`;
    const time = document.createElement('span');
    time.className = 'tl-time';
    time.textContent = item.time;
    row.append(name, time);
    box.appendChild(row);
  }
}

function addTestLog(label, message, ok) {
  const t = new Date();
  const pad = n => String(n).padStart(2, '0');
  S.testLog.unshift({
    label, message, ok,
    time: `${pad(t.getHours())}:${pad(t.getMinutes())}:${pad(t.getSeconds())}`,
  });
  if (S.testLog.length > 8) S.testLog.length = 8;
  renderTestLog();
}

async function runTest(kind) {
  if (S.testRunning) return;
  if (!isNative()) {
    toast('Сначала переключите G27 в Native-режим (PID C29B)', 'err');
    return;
  }
  const strength = clamp(Math.round(Number(S.testStrength) || 50), 1, 100);
  const duration = clamp(Math.round(Number(S.testDuration) || 500), 100, 3000);
  let action = 'test_force';
  let value = { magnitude: 0, duration_ms: duration };
  let label = '';
  if (kind === 'left') { value = { magnitude: -strength, duration_ms: duration }; label = `Влево · ${strength}% · ${duration} мс`; }
  else if (kind === 'right') { value = { magnitude: strength, duration_ms: duration }; label = `Вправо · ${strength}% · ${duration} мс`; }
  else { action = 'auto_test'; value = { magnitude: strength, duration_ms: duration }; label = `Авто-тест · ${strength}% · ${duration} мс`; }

  S.testRunning = true;
  S.testLabel = label;
  updateTestUi();
  const started = performance.now();
  const res = await callAction(action, value, { quiet: true });
  S.testRunning = false;
  const ms = Math.round(performance.now() - started);
  updateTestUi();
  const msg = res && res.ok ? (res.message || 'Выполнено') : (res && res.error ? res.error : 'Ошибка');
  addTestLog(label, msg, !!(res && res.ok));
  toast(msg, res && res.ok ? 'ok' : 'err');
}

// keep test button availability in sync while telemetry polling changes connectivity
setInterval(() => { if (S.state) updateTestUi(); }, 500);

/* ------------------------------- profiles ------------------------------ */

function renderProfiles() {
  const grid = $('#profile-grid');
  if (!grid || !S.state) return;
  const st = S.state;
  const cur = st.settings || {};
  const list = st.profiles || [];
  // avoid rebuilding the DOM on every poll if nothing changed
  const sig = JSON.stringify([cur.range, cur.gain, cur.autocenter, cur.invert, list]);
  if (sig === S.profilesSig) return;
  S.profilesSig = sig;

  grid.innerHTML = '';
  if (!list.length) {
    const empty = document.createElement('div');
    empty.className = 'empty-state';
    empty.textContent = 'Профилей пока нет.';
    grid.appendChild(empty);
    return;
  }
  for (const p of list) {
    const active = Number(p.range) === Number(cur.range) && Number(p.autocenter) === Number(cur.autocenter)
      && Number(p.gain) === Number(cur.gain) && !!p.invert === !!cur.invert;
    const card = document.createElement('article');
    card.className = 'card profile-card' + (active ? ' active' : '');

    const top = document.createElement('div');
    top.className = 'profile-top';
    const name = document.createElement('div');
    name.className = 'profile-name';
    name.textContent = p.name || 'Профиль';
    const badge = document.createElement('span');
    badge.className = 'badge' + (active ? ' active-badge' : '');
    badge.textContent = active ? 'АКТИВЕН' : p.builtin ? 'ВСТРОЕННЫЙ' : 'МОЙ';
    top.append(name, badge);

    const desc = document.createElement('div');
    desc.className = 'profile-desc';
    desc.textContent = p.description || '';

    const tags = document.createElement('div');
    tags.className = 'profile-tags';
    const addTag = (label, value) => {
      const t = document.createElement('span');
      t.className = 'ptag';
      t.append(document.createTextNode(label + ' '));
      const b = document.createElement('b');
      b.textContent = value;
      t.appendChild(b);
      tags.appendChild(t);
    };
    addTag('Диапазон', `${p.range}°`);
    addTag('Gain', `${p.gain}%`);
    addTag('Автоцентр', Number(p.autocenter) > 0 ? `${p.autocenter}%` : 'выкл');
    addTag('Инверсия', p.invert ? 'вкл' : 'выкл');

    const foot = document.createElement('div');
    foot.className = 'profile-foot';
    const note = document.createElement('span');
    note.className = 'card-note';
    note.textContent = p.builtin ? 'Готовый профиль' : 'Сохранён вами';
    const actions = document.createElement('div');
    actions.className = 'profile-actions';
    if (!p.builtin) {
      const del = document.createElement('button');
      del.type = 'button';
      del.className = 'btn small danger';
      del.textContent = 'Удалить';
      del.addEventListener('click', () => confirmDeleteProfile(p));
      actions.appendChild(del);
    }
    const apply = document.createElement('button');
    apply.type = 'button';
    apply.className = 'btn small primary';
    apply.textContent = active ? 'Применить снова' : 'Применить';
    apply.addEventListener('click', async () => {
      apply.disabled = true;
      apply.classList.add('loading');
      const res = await callAction('apply_profile', p.id, { quiet: true });
      if (res && res.ok) toast(res.message || 'Профиль применён', 'ok');
    });
    actions.appendChild(apply);
    foot.append(note, actions);
    card.append(top, desc, tags, foot);
    grid.appendChild(card);
  }
}

function confirmDeleteProfile(p) {
  openModal({
    title: `Удалить профиль «${p.name}»?`,
    body: 'Пользовательский профиль будет удалён из сохранённых настроек. Текущие параметры руля не изменятся.',
    confirmText: 'Удалить профиль',
    danger: true,
    onConfirm: async () => {
      const res = await callAction('delete_profile', p.id, { quiet: true });
      if (res && res.ok) toast(res.message || 'Профиль удалён', 'ok');
    },
  });
}

async function saveProfile() {
  const input = $('#profile-name');
  const name = input.value.trim();
  if (!name) {
    toast('Введите название профиля', 'err');
    input.focus();
    return;
  }
  const btn = $('#save-profile');
  btn.disabled = true;
  btn.classList.add('loading');
  const res = await callAction('save_profile', { name }, { quiet: true });
  btn.disabled = false;
  btn.classList.remove('loading');
  if (res && res.ok) {
    input.value = '';
    toast(res.message || 'Профиль сохранён', 'ok');
  }
}

/* ------------------------------ diagnostics ---------------------------- */

function computeDiagRows() {
  const st = S.state || {};
  const tel = S.tel;
  const dr = st.driver || {};
  const native = !!(tel.connected && tel.mode === 'native');
  const compat = !!(tel.connected && tel.mode === 'compat');
  const w = st.watcher || {};
  const ffbOk = !!(dr.registered && dr.clsid_ok && dr.dll64_ok && dr.dll32_ok);
  const rows = [];
  rows.push({
    icon: tel.connected ? 'ok' : 'bad', name: 'Устройство Logitech G27',
    value: tel.connected ? `Обнаружен · ${native ? 'Native (C29B)' : 'совместимость (C294)'}` : 'Не найден',
    path: '',
  });
  rows.push({
    icon: native ? 'ok' : compat ? 'warn' : 'bad', name: 'Режим работы',
    value: native ? `Native · PID ${tel.pid || 'C29B'} · прошивка ${st.device_version || '—'}` : compat ? 'Совместимость · 200° · DirectInput FFB недоступна' : 'Нет связи с рулём',
    path: '',
  });
  rows.push({
    icon: (dr.registered && dr.clsid_ok) ? 'ok' : 'bad', name: 'Регистрация DirectInput FFB',
    value: (dr.registered && dr.clsid_ok) ? 'Зарегистрирован в HKCU' : dr.registered ? 'CLSID не совпадает' : 'Не зарегистрирован',
    path: dr.oem_clsid || 'OEMForceFeedback\\CLSID — не задан',
  });
  rows.push({
    icon: dr.dll64_ok ? 'ok' : 'bad', name: '64-битная DLL эффектов',
    value: dr.dll64_ok ? 'Файл найден' : 'Файл не найден',
    path: dr.dll64 || 'Путь не указан',
  });
  rows.push({
    icon: dr.dll32_ok ? 'ok' : 'bad', name: '32-битная DLL эффектов (WOW64)',
    value: dr.dll32_ok ? 'Файл найден' : 'Файл не найден',
    path: dr.dll32 || 'Путь не указан',
  });
  rows.push({
    icon: dr.hvci === 1 ? 'ok' : 'warn', name: 'Изоляция ядра (HVCI)',
    value: dr.hvci === 1 ? 'Включена' : (dr.hvci > 1 || dr.hvci === undefined) ? 'Состояние недоступно' : 'Выключена',
    path: '',
  });
  rows.push({
    icon: (w.process || w.startup) ? 'ok' : 'info', name: 'Фоновый сторож Native',
    value: `Автозапуск: ${w.startup ? 'да' : 'нет'} · процесс: ${w.process ? 'работает' : 'не найден'}`,
    path: '',
  });
  rows.push({
    icon: 'info', name: 'Журнал драйвера',
    value: 'Последние события',
    path: st.log_path || '',
  });
  return { rows, ffbOk };
}

function renderDiag() {
  const list = $('#diag-list');
  if (!list || !S.state) return;
  const st = S.state;
  const { rows } = computeDiagRows();
  const bad = rows.filter(r => r.icon === 'bad').length;
  const warn = rows.filter(r => r.icon === 'warn').length;
  let headline, detail;
  if (bad > 0) {
    headline = 'Требуется внимание';
    detail = `Найдено проблем: ${bad}. Проверьте отмеченные пункты и нажмите «Перерегистрировать драйвер» при необходимости.`;
  } else if (warn > 0) {
    headline = 'Система работает, есть замечания';
    detail = `FFB-драйвер и руль готовы. Замечаний: ${warn} — они не мешают настройкам, но заслуживают проверки.`;
  } else {
    headline = 'Система готова к игре';
    detail = `G27 Hub ${st.app_version || '1.0.3'}: руль в Native-режиме, DirectInput FFB зарегистрирован. Запускайте игру и настраивайте силы в ней.`;
  }
  setText('#diag-summary', headline);
  setText('#diag-summary-text', detail);

  const sig = JSON.stringify(rows);
  if (sig === S.diagSig) return;
  S.diagSig = sig;
  list.innerHTML = '';
  for (const r of rows) {
    const row = document.createElement('div');
    row.className = 'diag-row';
    const ico = document.createElement('span');
    ico.className = `diag-ico ${r.icon}`;
    ico.textContent = r.icon === 'ok' ? '✓' : r.icon === 'bad' ? '×' : r.icon === 'warn' ? '!' : 'i';
    const main = document.createElement('div');
    main.className = 'diag-main';
    const nm = document.createElement('span');
    nm.className = 'diag-name';
    nm.textContent = r.name;
    const val = document.createElement('span');
    val.className = 'diag-val';
    val.textContent = r.value;
    main.append(nm, val);
    if (r.path) {
      const pth = document.createElement('div');
      pth.className = 'diag-path';
      pth.textContent = r.path;
      main.appendChild(pth);
    }
    row.append(ico, main);
    list.appendChild(row);
  }
}

async function loadLog() {
  const pre = $('#log-view');
  if (!pre) return;
  try {
    const res = await fetch('/api/log', { cache: 'no-store' });
    const text = await res.text();
    pre.textContent = text.trim() ? text : 'Журнал пока пуст. События драйвера появятся здесь после запуска игры или теста.';
    pre.scrollTop = pre.scrollHeight;
  } catch (e) {
    pre.textContent = 'Не удалось прочитать журнал: нет связи с G27 Hub.';
  }
}

async function copyReport() {
  if (!S.state) return;
  const rows = computeDiagRows().rows;
  const tel = S.tel;
  const lines = [
    `G27 Hub v${S.state.app_version || '1.0.3'} — диагностический отчёт`,
    `Дата: ${new Date().toLocaleString('ru-RU')}`,
    '',
    'КОМПОНЕНТЫ:',
    ...rows.map(r => `- ${r.name}: ${r.value}${r.path ? ' [' + r.path + ']' : ''}`),
    '',
    'ТЕЛЕМЕТРИЯ:',
    `connected=${!!tel.connected}, mode=${tel.mode}, pid=${tel.pid}, steer=${Number(tel.steer).toFixed(4)}, angle=${Number(tel.angle_deg).toFixed(2)}, range=${tel.range}`,
    `buttons=${JSON.stringify(tel.buttons || [])}, hat=${tel.hat}, pedals=${JSON.stringify(tel.pedals || {})}`,
    '',
    'STATE:',
    JSON.stringify(S.state, null, 2),
  ];
  const text = lines.join('\n');
  try {
    await navigator.clipboard.writeText(text);
    toast('Диагностический отчёт скопирован в буфер обмена', 'ok');
  } catch (e) {
    // fallback for restricted contexts
    const ta = document.createElement('textarea');
    ta.value = text;
    ta.style.position = 'fixed';
    ta.style.opacity = '0';
    document.body.appendChild(ta);
    ta.select();
    let ok = false;
    try { ok = document.execCommand('copy'); } catch (_) { ok = false; }
    ta.remove();
    toast(ok ? 'Диагностический отчёт скопирован в буфер обмена' : 'Не удалось скопировать отчёт', ok ? 'ok' : 'err');
  }
}

/* ------------------------------- navigation ---------------------------- */

function selectView(view) {
  if (!VIEW_META[view]) return;
  S.view = view;
  $$('.nav-item').forEach(b => {
    const on = b.dataset.view === view;
    b.classList.toggle('active', on);
    b.setAttribute('aria-current', on ? 'page' : 'false');
  });
  $$('.view').forEach(sec => sec.classList.toggle('active', sec.dataset.view === view));
  const m = VIEW_META[view];
  setText('#page-kicker', m.kicker);
  setText('#page-title', m.title);
  setText('#page-sub', m.sub);
  const content = $('.content');
  if (content) content.scrollTop = 0;
  if (view === 'diag') loadLog();
  if (view === 'test') updateTestUi();
}

/* -------------------------------- events ------------------------------- */

function bindRangeSlider(sliderId, labelId, minVal, onChangeQuiet, onFinal, formatLabel) {
  const el = $(sliderId);
  let timer = null;
  let pending = null;
  const applyLocal = v => {
    setText(labelId, formatLabel(v));
    updateFill(el);
  };
  el.addEventListener('input', () => {
    const v = Number(el.value);
    applyLocal(v);
    pending = v;
    clearTimeout(timer);
    timer = setTimeout(async () => {
      if (pending == null) return;
      const val = pending; pending = null;
      const res = await onChangeQuiet(val);
      if (res && res.ok) {
        // state is already updated by callAction
        if (document.activeElement !== el) el.value = S.state.settings[sliderId.includes('range') ? 'range' : sliderId.includes('gain') ? 'gain' : 'autocenter'];
      } else {
        await refreshState(true);
      }
    }, 170);
  });
  el.addEventListener('change', async () => {
    clearTimeout(timer);
    pending = null;
    const v = Number(el.value);
    applyLocal(v);
    await onFinal(v);
  });
}

function bindEvents() {
  $$('.nav-item').forEach(b => b.addEventListener('click', () => selectView(b.dataset.view)));

  // Range slider
  let rangeTimer = null, rangePending = null;
  const rangeSlider = $('#range-slider');
  const showRange = v => {
    setText('#range-value', String(v));
    updateFill(rangeSlider);
    $$('#range-presets .chip').forEach(b => b.classList.toggle('active', Number(b.dataset.range) === Number(v)));
  };
  rangeSlider.addEventListener('input', () => {
    const v = Number(rangeSlider.value);
    showRange(v);
    S.rangePending = v;
    clearTimeout(S.rangeTimer);
    S.rangeTimer = setTimeout(async () => {
      if (S.rangePending == null) return;
      const val = S.rangePending; S.rangePending = null;
      const res = await callAction('set_range', val, { quiet: true });
      if (!res.ok) await refreshState(true);
    }, 170);
  });
  rangeSlider.addEventListener('change', async () => {
    clearTimeout(S.rangeTimer);
    S.rangePending = null;
    const v = Number(rangeSlider.value);
    showRange(v);
    await callAction('set_range', v, { quiet: false });
  });
  $$('#range-presets .chip').forEach(b => b.addEventListener('click', async () => {
    const v = Number(b.dataset.range);
    clearTimeout(S.rangeTimer); S.rangePending = null;
    rangeSlider.value = v; showRange(v);
    await callAction('set_range', v, { quiet: false });
  }));

  // Gain
  const gainSlider = $('#gain-slider');
  const showGain = v => { setText('#gain-value', `${v}%`); updateFill(gainSlider); };
  gainSlider.addEventListener('input', () => {
    const v = Number(gainSlider.value);
    showGain(v);
    S.gainPending = v;
    clearTimeout(S.gainTimer);
    S.gainTimer = setTimeout(async () => {
      if (S.gainPending == null) return;
      const val = S.gainPending; S.gainPending = null;
      const res = await callAction('set_gain', val, { quiet: true });
      if (!res.ok) await refreshState(true);
    }, 170);
  });
  gainSlider.addEventListener('change', async () => {
    clearTimeout(S.gainTimer); S.gainPending = null;
    const v = Number(gainSlider.value); showGain(v);
    await callAction('set_gain', v, { quiet: false });
  });

  // Auto-centre
  const acSlider = $('#autocenter-slider');
  const showAc = v => { setText('#autocenter-value', v > 0 ? `${v}%` : 'Выкл'); updateFill(acSlider); };
  acSlider.addEventListener('input', () => {
    const v = Number(acSlider.value); showAc(v); S.acPending = v;
    clearTimeout(S.acTimer);
    S.acTimer = setTimeout(async () => {
      if (S.acPending == null) return;
      const val = S.acPending; S.acPending = null;
      const res = await callAction('set_autocenter', val, { quiet: true });
      if (!res.ok) await refreshState(true);
    }, 170);
  });
  acSlider.addEventListener('change', async () => {
    clearTimeout(S.acTimer); S.acPending = null;
    const v = Number(acSlider.value); showAc(v);
    await callAction('set_autocenter', v, { quiet: false });
  });

  // Invert / log / auto-watch
  $('#invert-toggle').addEventListener('change', async e => {
    const el = e.target;
    const res = await callAction('set_invert', el.checked, { quiet: false });
    if (!res.ok) await refreshState(true);
  });
  $$('#log-seg button').forEach(b => b.addEventListener('click', async () => {
    $$('#log-seg button').forEach(x => x.classList.toggle('active', x === b));
    const res = await callAction('set_log_level', Number(b.dataset.log), { quiet: true });
    if (res.ok) toast(res.message || 'Уровень журнала изменён', 'ok');
  }));
  $('#autowatch-toggle').addEventListener('change', async e => {
    const res = await callAction('set_auto_watch', e.target.checked, { quiet: false });
    if (!res.ok) await refreshState(true);
  });

  // LEDs
  $$('#led-row .led-btn').forEach(b => b.addEventListener('click', async () => {
    const i = Number(b.dataset.led);
    const cur = Number((S.state && S.state.settings.leds) || 0);
    const mask = cur ^ (1 << i);
    await callAction('set_leds', mask, { quiet: true });
  }));
  $('#leds-off').addEventListener('click', () => callAction('set_leds', 0, { quiet: true }));
  $('#leds-on').addEventListener('click', () => callAction('set_leds', 31, { quiet: true }));

  // Quick actions
  $('#quick-native').addEventListener('click', async e => {
    const btn = e.currentTarget;
    btn.classList.add('loading'); btn.disabled = true;
    const res = await callAction('native', null, { quiet: true });
    btn.classList.remove('loading'); btn.disabled = false;
    if (res.ok) toast(res.message || 'Native-режим установлен', 'ok');
  });
  $('#quick-stop').addEventListener('click', async () => {
    const res = await callAction('stop_force', null, { quiet: true });
    if (res.ok) toast(res.message || 'Мотор остановлен', 'ok');
  });

  // Test bench sliders
  const ts = $('#test-strength'), td = $('#test-duration');
  const showTest = () => {
    S.testStrength = Number(ts.value);
    S.testDuration = Number(td.value);
    setText('#test-strength-value', `${S.testStrength}%`);
    setText('#test-duration-value', `${S.testDuration} мс`);
    updateFill(ts); updateFill(td);
  };
  ts.addEventListener('input', showTest);
  td.addEventListener('input', showTest);
  showTest();
  $('#test-left').addEventListener('click', () => runTest('left'));
  $('#test-right').addEventListener('click', () => runTest('right'));
  $('#test-auto').addEventListener('click', () => runTest('auto'));
  $('#test-stop').addEventListener('click', async () => {
    const res = await callAction('stop_force', null, { quiet: true });
    if (res.ok) toast(res.message || 'Мотор остановлен', 'ok');
  });
  $('#test-log-clear').addEventListener('click', () => { S.testLog = []; renderTestLog(); });

  // Profiles
  $('#save-profile').addEventListener('click', saveProfile);
  $('#profile-name').addEventListener('keydown', e => { if (e.key === 'Enter') { e.preventDefault(); saveProfile(); } });

  // Diagnostics
  $('#diag-refresh').addEventListener('click', async () => {
    S.diagSig = '';
    await callAction('refresh', null, { quiet: true });
    await loadLog();
    toast('Диагностика обновлена', 'ok');
  });
  $('#diag-repair').addEventListener('click', () => {
    openModal({
      title: 'Перерегистрировать драйвер FFB?',
      body: 'Будут обновлены записи DirectInput FFB в HKCU\\Software и указаны актуальные пути к 64- и 32-битной DLL рядом с G27 Hub. Руль и настройки не изменятся. Уже запущенную игру нужно перезапустить после операции.',
      confirmText: 'Перерегистрировать',
      danger: false,
      onConfirm: async () => {
        const res = await callAction('repair_driver', null, { quiet: true });
        if (res && res.ok) { toast(res.message || 'Драйвер перерегистрирован', 'ok'); await loadLog(); }
      },
    });
  });
  $('#diag-unregister').addEventListener('click', () => {
    openModal({
      title: 'Снять регистрацию DirectInput FFB?',
      body: 'Игры перестанут получать обратную связь, пока драйвер не будет зарегистрирован снова. Руль продолжит работать как обычный игровой контроллер. Вернуть FFB можно кнопкой «Перерегистрировать драйвер».',
      confirmText: 'Снять регистрацию',
      danger: true,
      onConfirm: async () => {
        const res = await callAction('unregister_driver', null, { quiet: true });
        if (res && res.ok) toast(res.message || 'Регистрация снята', 'ok');
      },
    });
  });
  $('#diag-open-log').addEventListener('click', async () => {
    const res = await callAction('open_log_folder', null, { quiet: true });
    if (res && res.ok) toast(res.message || 'Папка журнала открыта', 'ok');
  });
  $('#diag-copy').addEventListener('click', copyReport);
  $('#log-refresh').addEventListener('click', loadLog);

  // Modal
  $('#modal-cancel').addEventListener('click', closeModal);
  $('#modal-confirm').addEventListener('click', () => {});
  $('#modal').addEventListener('mousedown', e => {
    if (e.target === $('#modal')) closeModal();
  });
  document.addEventListener('keydown', e => {
    if (e.key === 'Escape' && !$('#modal').classList.contains('hidden')) closeModal();
  });
}

/* --------------------------------- init -------------------------------- */

function init() {
  createButtons();
  renderGaugeTicks(900);
  bindEvents();
  renderTestLog();
  updateTestUi();
  refreshState();
  pollTelemetry();
  pollState();
  requestAnimationFrame(animate);
}

if (document.readyState === 'loading') {
  document.addEventListener('DOMContentLoaded', init);
} else {
  init();
}
