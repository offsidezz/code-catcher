'use strict';
const $ = (id) => document.getElementById(id);
const all = (selector) => [...document.querySelectorAll(selector)];
const api = () => window.pywebview.api;

let state = { codes: [], accounts: [], settings: null, microsoft: {} };
let drawn = '';
const EVERYONE = '*';  // «*работа»: ящики группы
const isMany = (account) => account[0] === EVERYONE;
const box = { account: '', folder: 'INBOX', folders: [], items: [], query: '', filter: new Set(), leaving: new Set(), selected: new Set(), left: 0, total: 0, request: 0 };
let opened = null;
const ONLINE = 'Подключён';

function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;  // тексты писем только так, не HTML
  return node;
}

function button(text, className, action) {
  const node = el('button', className, text);
  node.type = 'button';
  node.onclick = action;
  return node;
}

let toastTimer;
function toast(text) {
  $('toast').textContent = text;
  $('toast').hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => { $('toast').hidden = true; }, 3500);
}

async function copy(text) {
  await api().copy(text);
  toast(`Скопировано: ${text.length > 40 ? 'готово' : text}`);
}

function showTab(name) {
  all('nav button').forEach((b) => b.setAttribute('aria-selected', String(b.dataset.tab === name)));
  all('main > section').forEach((s) => { s.hidden = s.id !== name; });
}

function when(seconds) {
  const date = new Date(seconds * 1000);
  return date.toDateString() === new Date().toDateString()
    ? date.toLocaleTimeString(lang.code, { hour: '2-digit', minute: '2-digit' })
    : date.toLocaleDateString(lang.code, { day: 'numeric', month: 'short', year: date.getFullYear() === new Date().getFullYear() ? undefined : 'numeric' });
}

/* ---------- оформление ---------- */
function applyLook(settings) {
  applyColors(settings);
  document.body.classList.toggle('compact', settings.compact);
  document.body.classList.toggle('split', settings.split_view);
  ['checks', 'stars', 'time'].forEach((k) => document.body.classList.toggle(`no-${k}`, !settings[`show_${k}`]));
  all('nav button').forEach((b) => { b.hidden = settings.hidden_tabs.includes(b.dataset.tab); });
  all('[data-list]').forEach((list) => list.querySelectorAll('button').forEach((b) =>
    b.setAttribute('aria-pressed', String(!settings[list.dataset.list].includes(b.dataset.value)))));
  all('[data-removable]').forEach((list) => {
    const key = list.dataset.removable;
    list.replaceChildren(...settings[key].map((value) => {
      const chip = button(`${key === 'auto_languages' ? langName(value) : value} ×`, 'btn small',
        () => save({ [key]: state.settings[key].filter((v) => v !== value) }));
      chip.setAttribute('aria-label', `Убрать ${value}`);
      return chip;
    }));
  });
}

let edits = 0;  // ответ, начатый до сохранения, не должен вернуть старые настройки
async function save(changes) {
  edits += 1;
  const result = await api().set_settings(changes);
  edits += 1;
  if (!result.ok) { toast(result.error); return; }
  state.settings = result.settings;
  applyLook(result.settings);
  drawLook();
  drawExtras();
  if (changes.colors) {
    api().apply_title();
    if (opened && opened.message && !opened.translated) showBody();
  }
}

function formColors() {
  return Object.fromEntries(all('[data-color]').map((input) => [input.dataset.color, input.value]));
}

async function addTheme(name, colors) {
  const theme = { id: `my-${Date.now()}`, name: name.slice(0, 30) || 'Моя тема', colors };
  await save({ custom_themes: [...state.settings.custom_themes, theme], theme: theme.id, colors });
}

/* ---------- коды, ящики, настройки ---------- */
function draw() {
  const { codes, settings, microsoft } = state;
  drawCodes(codes);
  drawBoxes();
  $('deeplKey').placeholder = state.deepl ? 'Ключ сохранён' : 'Вставьте ключ';
  $('providers').textContent = Object.keys(state.providers).map(t).join(', ');
  $('modeHint').textContent = settings.mode === 'manual'
    ? `Проверка по ${settings.hotkey} или кнопке`
    : `Почта проверяется сама. ${settings.hotkey}: проверить сразу`;
  if (document.activeElement !== $('hotkey')) $('hotkey').value = settings.hotkey;
  drawExtras();
  $('hotkeyHint').textContent = state.hotkey_ok ? 'Проверить почту и скопировать свежий код' : 'Это сочетание занято другой программой, выберите другое';
  $('msBox').hidden = !microsoft.message;
  $('msText').textContent = microsoft.code ? `Введите в браузере код ${microsoft.code}. ${microsoft.message}` : microsoft.message || '';
  $('msCopy').hidden = !microsoft.code;
  $('msCopy').onclick = () => copy(microsoft.code);

  all('[data-key]').forEach((input) => {
    if (input === document.activeElement && input.type !== 'checkbox') return;
    const value = settings[input.dataset.key];
    if (input.type === 'checkbox') input.checked = value; else input.value = value;
  });
  if (document.activeElement !== $('pageSize')) $('pageSize').value = String(settings.page_size);
  drawAccountSelect();
}

async function refresh() {
  const before = edits;
  const next = await api().state();
  if (next.locked) { showLock(); return; }
  const { go } = next;
  delete next.now;
  delete next.go;
  if (go) setTimeout(() => goTo(go));
  if (!next.settings || before !== edits) return;  // файл на миг занят или настройки уже новее
  const text = JSON.stringify(next);
  if (text === drawn) return;
  drawn = text;
  const first = !state.settings;
  state = next;
  if (first) { applyLook(state.settings); drawLook(); }
  draw();
}

/* ---------- уведомления одной почты ---------- */
const BELL = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M6 17V11a6 6 0 0 1 12 0v6l1.5 2h-15zM10 21h4"/><path class="off" d="M4 4l16 16"/></svg>';

async function setNotify(address, on) {
  const result = await api().account_watch(address, on);
  toast(!result.ok ? result.error : on ? 'Коды и уведомления этой почты включены' : 'Эта почта теперь молчит: письма на месте, коды и окошки не приходят');
  drawn = '';
  await refresh();
}

function bell(account) {
  const node = button('', 'bell', () => setNotify(account.address, !account.watch));
  node.innerHTML = BELL;
  node.setAttribute('aria-pressed', String(account.watch));
  node.title = account.watch ? 'Выключить уведомления' : 'Включить уведомления';
  node.setAttribute('aria-label', node.title);
  return node;
}

/* ---------- ящики ---------- */
function providerOf(address) {
  const domain = address.split('@')[1].toLowerCase();
  return Object.keys(state.providers).find((name) => state.providers[name].includes(domain)) || domain;
}

const nameOf = (address) => (state.accounts.find((a) => a.address === address) || {}).name || address;

function avatar(address) {
  const node = el('span', 'avatar raw', nameOf(address)[0].toUpperCase());
  let hash = 0;
  for (const c of address) hash = (hash * 31 + c.charCodeAt(0)) % 360;
  const known = state.accounts.find((a) => a.address === address);
  node.style.background = (known && known.color) || `hsl(${hash} 45% 38%)`;
  return node;
}

function drawBoxes() {
  if ($('accounts').contains(document.activeElement) && document.activeElement.closest('details')) return;  // человек сейчас пишет
  const needle = $('boxSearch').value.trim().toLowerCase();
  const online = state.accounts.filter((a) => a.status === ONLINE).length;
  $('boxCount').textContent = state.accounts.length ? `${state.accounts.length}, на связи ${online}` : '';
  $('accounts').replaceChildren(...state.accounts.filter((a) => `${a.address} ${a.name} ${a.group}`.toLowerCase().includes(needle)).map((account) => {
    const card = el('div', 'card');
    const head = el('div', 'cardhead');
    const info = el('div', 'grow');
    info.append(el('div', 'address', nameOf(account.address)), el('span', 'sub raw', account.name ? account.address : providerOf(account.address)));
    info.firstChild.title = account.address;
    head.append(avatar(account.address), info);
    const status = el('div', 'status');
    status.append(el('span', account.status === ONLINE ? 'dot on' : 'dot'), el('span', '', account.status));
    const watch = el('input', 'switch');
    watch.type = 'checkbox';
    watch.checked = account.watch;
    watch.onchange = () => setNotify(account.address, watch.checked);
    const label = el('label', 'watch', 'Коды и уведомления');
    label.append(watch);
    const actions = el('div', 'cardactions');
    const remove = button('Удалить', 'btn small', async () => {
      // второе нажатие подтверждает
      if (!remove.dataset.sure) { remove.dataset.sure = '1'; remove.textContent = 'Точно удалить?'; return; }
      await api().account_remove(account.address);
      refresh();
    });
    actions.append(button('Письма', 'btn small', () => { showTab('mail'); if (openAccount(account.address)) drawPicker(); }), remove);
    card.append(head, status, label, boxDetails(account), actions);
    return card;
  }));
}

/* ---------- почта ---------- */
const keyOf = (item) => `${item.account}|${item.folder}|${item.uid}`;
const boxName = (account) => (account === EVERYONE ? 'Все ящики' : isMany(account) ? account.slice(1) : nameOf(account));
const groupsOf = () => [...new Set(state.accounts.map((a) => a.group).filter(Boolean))].sort();

function drawAccountSelect() {
  const addresses = state.accounts.map((a) => a.address);
  const choices = [...(addresses.length > 1 ? [EVERYONE] : []), ...groupsOf().map((g) => EVERYONE + g), ...addresses];
  if (!choices.includes(box.account)) {
    openAccount(choices.includes(state.settings.last_box) ? state.settings.last_box : choices[0] || '');
  }
  drawPicker();
}

function togglePicker(open) {
  $('pickerList').hidden = !open;
  $('pickerButton').setAttribute('aria-expanded', String(open));
}

function drawPicker() {
  $('picker').hidden = !state.accounts.length;
  if (!box.account) return;
  const face = (account) => (isMany(account) ? el('span', 'avatar everyone raw', account === EVERYONE ? '∞' : account[1].toUpperCase()) : avatar(account));
  $('pickerButton').replaceChildren(face(box.account), el('span', box.account === EVERYONE ? '' : 'address', boxName(box.account)), el('span', '', '▾'));
  const everyone = [...(state.accounts.length > 1 ? [EVERYONE] : []), ...groupsOf().map((g) => EVERYONE + g)].map((address) => ({ address }));
  $('pickerList').replaceChildren(...[...everyone, ...state.accounts].map((account) => {
    const item = button('', 'option', () => {
      togglePicker(false);
      showTab('mail');
      if (account.address === box.account || !openAccount(account.address)) return;
      drawPicker();
      save({ last_box: account.address });
    });
    item.setAttribute('role', 'option');
    item.setAttribute('aria-selected', String(account.address === box.account));
    item.append(face(account.address), el('span', account.address === EVERYONE ? 'grow' : 'address', boxName(account.address)));
    if (!account.status) return item;
    if (account.watch) item.append(el('span', account.status === ONLINE ? 'dot on' : 'dot'));
    const line = el('div', account.watch ? 'optionline' : 'optionline quiet');
    line.append(item, bell(account));
    return line;
  }));
}

function openAccount(address) {
  closeLetter();
  box.busy = !!address;
  Object.assign(box, { account: address, folder: 'INBOX', folders: [], items: [], query: '', left: 0, total: 0 });
  $('search').value = '';
  box.selected.clear();
  loadFolders(address, ++box.request);
  return true;
}

async function loadFolders(address, request) {
  drawFolders();
  drawRows();
  if (!address) { $('listStatus').textContent = 'Добавьте почту во вкладке «Ящики»'; return; }
  $('listStatus').textContent = 'Подключаюсь…';
  await showCached(address, isMany(address) ? 'role:inbox' : 'INBOX', request);
  if (request !== box.request) return;
  const result = await api().folders(address);
  if (request !== box.request) return;
  if (!result.ok) { box.busy = false; $('listStatus').textContent = result.error; if (!box.items.length) drawEmpty(); return; }
  box.folders = result.folders;
  box.folder = (box.folders.find((f) => f.role === 'inbox') || { id: 'INBOX' }).id;
  drawFolders();
  load(true);
}

function drawFolders() {
  const hidden = state.settings ? state.settings.hidden_folders : [];
  $('folders').replaceChildren(...[...box.folders.filter((f) => !hidden.includes(f.role)), ...ownFolders()].map((folder) => {
    const node = button('', folder.role === 'custom' ? 'folder raw' : 'folder', () => {
      closeLetter();
      box.folder = folder.id;
      box.query = $('search').value = '';
      drawFolders();
      load(true);
    });
    node.setAttribute('aria-current', String(!box.query && folder.id === box.folder));
    node.append(icon(folderIcon(folder)), el('span', '', folder.name));
    node.title = folder.name;
    return node;
  }));
}

async function load(fresh) {
  if (!box.account) return;
  const request = ++box.request;
  box.busy = true;
  if (fresh) { box.items = []; box.left = 0; box.total = 0; box.selected.clear(); drawRows(); }
  $('filters').hidden = box.folder[0] === '@';
  if (box.folder[0] === '@' && !box.query) { await loadOwn(box.folder, request); return; }
  if (fresh && !box.query && !box.filter.size) { await showCached(box.account, box.folder, request); if (request !== box.request) return; }
  $('listStatus').textContent = box.query ? 'Ищу…' : 'Загружаю…';
  $('more').disabled = true;
  const result = await api().messages(box.account, box.folder, box.query, fresh, Number($('pageSize').value), [...box.filter].join(','));
  if (request !== box.request) return;  // уже открыли другую папку
  box.busy = false;
  $('more').disabled = false;
  if (!result.ok) { $('listStatus').textContent = box.items.length ? `Без связи, показаны сохранённые письма (${result.error})` : result.error; if (!box.items.length) drawEmpty(); return; }
  if (fresh) box.items = [];
  box.items.push(...result.items);
  box.left = result.left;
  box.total = result.total;
  drawRows();
  if (result.problems.length) toast(`Не ответили: ${result.problems.join('; ')}`);
}

function visibleItems() {
  const needle = box.query ? '' : $('search').value.trim().toLowerCase();
  const later = new Set(box.folder === '@later' ? [] : (state.snoozed || []).map((m) => m.message_id));
  const items = box.items.filter((m) => !box.leaving.has(keyOf(m)) && !(m.message_id && later.has(m.message_id))
    && `${m.sender} ${m.address} ${m.subject}`.toLowerCase().includes(needle));
  if (!state.settings || !state.settings.threads) return items;
  // из переписки в списке остаётся самое новое письмо
  const heads = new Map();
  return items.filter((m) => {
    m.mates = [m];
    const root = m.thread && `${m.account}|${m.folder}|${m.thread}`;
    if (!root) return true;
    if (heads.has(root)) { heads.get(root).mates.push(m); return false; }
    heads.set(root, m);
    return true;
  });
}

function drawRows() {
  const focused = document.activeElement && document.activeElement.dataset.key;
  $('rows').replaceChildren(...visibleItems().map((item) => {
    const key = keyOf(item);
    const row = el('div', item.seen ? 'letter' : 'letter unread');
    row.classList.toggle('current', !!opened && opened.key === key);
    row.dataset.key = key;
    row.tabIndex = 0;
    const check = el('input', 'check');
    check.type = 'checkbox';
    check.checked = box.selected.has(key);
    check.setAttribute('aria-label', 'Выбрать письмо');
    check.onclick = (e) => e.stopPropagation();
    check.onchange = () => { check.checked ? box.selected.add(key) : box.selected.delete(key); drawBulk(); };
    const star = button('', 'star', async (e) => {
      e.stopPropagation();
      const result = await api().mark(item.account, item.folder, [item.uid], 'flagged', !item.flagged);
      if (!result.ok) return toast(result.error);
      item.flagged = !item.flagged;
      drawRows();
    });
    star.append(icon('star'));
    star.title = 'Пометить';
    star.setAttribute('aria-label', 'Пометить');
    star.setAttribute('aria-pressed', String(item.flagged));
    const own = box.folder[0] === '@';
    const face = el('span', 'face');
    face.append(senderFace(item));
    if (isMany(box.account)) {
      const mine = el('i', 'own');  // в какой из ящиков пришло
      mine.style.background = avatar(item.account).style.background;
      face.append(mine);
      face.title = item.account;
    }
    if (!own) { face.append(check);  }
    const tags = el('span', 'tags');
    if (!own) tags.append(star);
    if (item.mates && item.mates.length > 1) { const count = el('span', 'count', String(item.mates.length)); count.title = 'Писем в переписке'; tags.append(count); }
    if (item.files) { const clip = el('span', 'count'); clip.append(icon('clip')); clip.title = 'Есть вложения'; tags.append(clip); }
    if (item.code) tags.append(button(item.code, 'btn small code', (e) => { e.stopPropagation(); copy(item.code); }));
    row.append(face, el('span', 'who', item.sender), el('span', 'subject', item.subject), tags, el('time', '', item.date ? when(item.date) : ''));
    row.onclick = () => openRow(item);
    row.onkeydown = (e) => { if (e.key === 'Enter' && e.target === row) openRow(item); };
    return row;
  }));
  if (!$('rows').children.length) drawEmpty();
  if (focused) focusRow(focused);
  $('more').hidden = box.left <= 0;
  $('listStatus').textContent = box.total ? `${box.items.length} из ${box.total}` : box.query ? 'Ничего не нашлось' : 'Писем нет';
  drawBulk();
}

// пустой список: пока грузится, видны бледные строки, потом пояснение
function drawEmpty() {
  if (box.busy) { $('rows').replaceChildren(...Array.from({ length: 6 }, () => el('div', 'ghost'))); return; }
  const node = el('div', 'nothing', box.query || $('search').value.trim() ? 'Ничего не нашлось' : 'Писем нет');
  node.prepend(icon('mail'));
  $('rows').replaceChildren(node);
}

const FACES = ['#4f6fe0', '#2a8f63', '#b84d70', '#a66a14', '#7453cc', '#0c7f96', '#bd4f2b', '#466f91', '#84529a', '#4f7d32', '#5a6270'];
function senderFace(item) {
  const who = (item.address || item.sender || '?').toLowerCase();
  let hash = 0;
  for (const c of who) hash = (hash * 31 + c.charCodeAt(0)) % 100003;
  const letter = [...(item.sender || item.address || '?')].find((c) => /[\p{L}\d]/u.test(c)) || '?';
  const node = el('span', 'avatar raw', letter.toUpperCase());
  node.style.background = FACES[hash % FACES.length];
  return node;
}

function focusRow(key) {
  const row = [...$('rows').children].find((r) => r.dataset.key === key);
  if (row) row.focus();
}

function drawBulk() {
  const keys = visibleItems().map(keyOf);
  // выбранное, что ушло из вида, больше не выбрано: иначе кнопки тронули бы письма, которых не видно
  box.selected = new Set(keys.filter((key) => box.selected.has(key)));
  const { size } = box.selected;
  $('bulk').hidden = !size;
  $('bulkCount').textContent = `Выбрано: ${size}`;
  $('rows').classList.toggle('picking', size > 0);
  $('selectAll').checked = size > 0 && size === keys.length;
}

async function act(name, keys) {
  const chosen = visibleItems().filter((item) => keys.includes(keyOf(item)));
  const listed = new Set(chosen.flatMap((item) => item.mates || [item]));
  // письмо могли открыть из окошка или переписки: в списке его нет
  if (opened && keys.includes(opened.key) && ![...listed].some((item) => keyOf(item) === opened.key)) listed.add(opened.item);
  const items = [...listed].filter((item) => item.folder[0] !== '@');
  if (!items.length) return;
  const groups = Object.values(Object.groupBy(items, (item) => `${item.account}|${item.folder}`));
  const run = (call) => Promise.all(groups.map(async (group) => ({ group, result: await call(group[0].account, group[0].folder, group.map((item) => item.uid)) })));
  box.selected.clear();
  if (name === 'read' || name === 'unread') {
    const results = await run((account, folder, uids) => api().mark(account, folder, uids, 'seen', name === 'read'));
    results.forEach(({ result, group }) => (result.ok ? group.forEach((item) => { item.seen = name === 'read'; }) : toast(result.error)));
    drawRows();
    return;
  }
  const move = name.startsWith('folder:')
    ? (account, folder, uids) => api().move_folder(account, folder, uids, name.slice(7))
    : (account, folder, uids) => api().move(account, folder, uids, name);
  const names = { trash: 'Перемещено в корзину', junk: 'Перемещено в спам', inbox: 'Перемещено во входящие' };
  leaveList(items);
  const keysGone = items.map(keyOf);
  const back = () => { keysGone.forEach((key) => box.leaving.delete(key)); drawRows(); };
  later(names[name] || 'Перемещено в папку', async () => {
    const results = await run(move);
    const failed = results.find(({ result }) => !result.ok);
    const done = new Set(results.filter(({ result }) => result.ok).flatMap(({ group }) => group));
    const before = box.items.length;
    box.items = box.items.filter((item) => !done.has(item));
    box.total -= before - box.items.length;
    if (failed) toast(failed.result.error);
    // убранное письмо больше не напоминает о себе
    const waiting = (state.snoozed || []).filter((m) => [...done].some((item) => item.message_id && item.message_id === m.message_id));
    await Promise.all(waiting.map((m) => api().unsnooze(m.message_id)));
    if (waiting.length) await refresh();
    back();
    if (!box.items.length && box.left > 0) load(false);
  }, back);
}

// убрать письма из списка и перейти к следующему, чтобы разбирать почту подряд
function leaveList(items) {
  const before = visibleItems();
  const place = before.findIndex((item) => items.includes(item));
  const reading = opened && items.some((item) => keyOf(item) === opened.key);
  items.forEach((item) => box.leaving.add(keyOf(item)));
  if (reading) closeLetter();
  drawRows();
  const rest = visibleItems();
  const next = rest[Math.min(place, rest.length - 1)];
  if (next && place >= 0) { if (reading) openLetter(next); else focusRow(keyOf(next)); }
}

function closeLetter() {
  opened = null;
  engine.release();
  document.body.classList.remove('reading');
  READER_BARS.forEach((id) => { $(id).hidden = true; });
  $('body').srcdoc = '';
  all('#rows .current').forEach((row) => row.classList.remove('current'));
  return true;
}

const READER_BARS = ['langBar', 'linkBar', 'warnBar', 'confirmBar', 'noteBar', 'selectBar', 'thread'];

async function openLetter(item, delay = 0) {
  const folder = box.folders.find((f) => f.id === box.folder);
  const junk = !!folder && folder.role === 'junk' && !box.query;
  const trusted = state.settings.show_images || state.settings.image_senders.includes((item.address || '').toLowerCase());
  const token = { item, key: keyOf(item), junk, images: trusted && !junk };
  opened = token;
  document.body.classList.add('reading');
  all('#rows .letter').forEach((row) => {
    row.classList.toggle('current', row.dataset.key === token.key);
    if (row.dataset.key === token.key) row.scrollIntoView({ block: 'nearest' });
  });
  $('readSubject').textContent = item.subject;
  $('readFrom').textContent = 'Открываю…';
  $('files').replaceChildren();
  [...READER_BARS, 'readCode', 'showImages', 'trustImages', 'translate', 'unsubscribe', 'reply', 'replyAll', 'forward', 'summary', 'later', 'moreActions', 'dim'].forEach((id) => { $(id).hidden = true; });
  $('body').srcdoc = '';
  // при быстром листании клавишами промежуточные письма не открываем
  if (delay) await new Promise((done) => setTimeout(done, delay));
  if (opened !== token) return;
  const result = await api().read(item.account, item.folder, item.uid);
  if (opened !== token) return;
  if (!result.ok) { $('readFrom').textContent = result.error; return; }
  if (state.settings.mark_seen && !result.offline) item.seen = true;
  if (result.offline) toast('Нет связи: показана сохранённая копия');
  const message = result.message;
  token.message = message;
  $('readSubject').textContent = message.subject;
  $('readFrom').replaceChildren(el('span', 'raw', `${message.sender} <${message.address}>`), el('span', '', ' · кому: '),
    el('span', 'raw', message.to), el('span', 'raw', item.date ? ` · ${when(item.date)}` : ''));
  $('readCode').hidden = !message.code;
  $('readCode').textContent = `Скопировать ${message.code}`;
  $('readCode').onclick = () => copy(message.code);
  $('reply').hidden = !message.reply_to;
  // в спаме отписка только подтвердит, что адрес живой
  $('unsubscribe').hidden = junk || !message.unsubscribe.kind;
  drawFiles(token);
  drawReader(token);
  showBody();
  drawRows();
  offerTranslation(token);
}

/* ---------- отписка ---------- */
function ask(text, label, action) {
  $('linkText').textContent = text;
  $('linkOpen').textContent = label;
  $('linkBar').hidden = false;
  $('linkOpen').onclick = () => { $('linkBar').hidden = true; action(); };
}

function startUnsubscribe() {
  const way = opened.message.unsubscribe;
  if (way.kind === 'mail') { openCompose({ account: opened.item.account, to: way.to, subject: way.subject, text: way.body }); return; }
  if (way.kind === 'link') { ask(`Страница отписки откроется в браузере: ${way.url}`, 'Открыть', () => api().open_url(way.url)); return; }
  ask(`Отписаться от «${opened.message.sender}»? Запрос уйдёт на ${way.host}`, 'Отписаться', async () => {
    const result = await api().unsubscribe();
    toast(result.ok ? 'Запрос на отписку принят' : result.error);
  });
}

/* ---------- клавиши ---------- */
function onKey(event) {
  const target = event.target;
  if (event.key === 'Escape' && !$('pickerList').hidden) return;  // Esc закроет только список почт
  if ($('mail').hidden || !$('viewer').hidden || !$('welcome').hidden || !$('lock').hidden || event.ctrlKey || event.altKey || event.metaKey) return;
  if (target.closest && target.closest('input:not([type=checkbox]), textarea, select, #pickerList')) return;
  const items = visibleItems();
  const focused = document.activeElement && document.activeElement.dataset.key;
  const key = opened ? opened.key : focused;
  const place = items.findIndex((item) => keyOf(item) === key);
  if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
    event.preventDefault();
    const next = items[place < 0 ? 0 : place + (event.key === 'ArrowDown' ? 1 : -1)];
    if (!next) return;
    if (opened) openLetter(next, 180); else focusRow(keyOf(next));
  } else if (event.key === 'Delete' && !event.repeat) {
    const keys = opened ? [opened.key] : box.selected.size ? [...box.selected] : place >= 0 ? [key] : [];
    if (keys.length) act('trash', keys);
  } else if (event.key === 'Escape' && opened) {
    if (!$('linkBar').hidden) { $('linkBar').hidden = true; return; }
    const last = opened.key;
    closeLetter();
    drawRows();
    focusRow(last);
  }
}

// невидимые картинки нужны только для слежки
function isTracker(image) {
  const tiny = (value) => /^\s*[0-2](px)?\s*$/.test(value || '');
  const { width, height, display, visibility } = image.style;
  return tiny(image.getAttribute('width')) || tiny(image.getAttribute('height')) || tiny(width) || tiny(height)
    || display === 'none' || visibility === 'hidden';
}

function cleanLetter(html) {
  const doc = new DOMParser().parseFromString(html, 'text/html');  // разбор ничего не загружает
  doc.querySelectorAll('img').forEach((image) => {
    if (/^https?:/i.test(image.getAttribute('src') || '') && isTracker(image)) image.remove();
  });
  return doc.documentElement.outerHTML;
}

function plainLetter(text) {
  const root = el('div');
  // длинные строки переносит сама почтовая программа, это не конец абзаца
  text.split('\n').reduce((last, line) => {
    if (last && last.dataset.end > 60 && line.trim()) {
      last.textContent += ` ${line.trim()}`;
      last.dataset.end = line.length;
      return last;
    }
    const node = el('div', '', line || '\u00a0');
    node.dataset.end = line.length;
    root.append(node);
    return node;
  }, null);
  root.style.cssText = 'white-space:pre-wrap;font:14px/1.5 Segoe UI,sans-serif';
  return root.outerHTML;
}

function showBody() {
  const { message, images } = opened;
  opened.translated = false;
  $('showImages').hidden = images || !/<img|url\(/i.test(message.html);
  $('trustImages').hidden = $('showImages').hidden || opened.junk || !message.address;
  // у писем с оформлением свои цвета, а простой текст красим под тему
  const [paper, ink] = message.html ? ['#fff', '#111'] : ['transparent', state.settings.colors.text];
  const night = !isLight(state.settings.colors.bg);  // рамка прозрачна, только если её светлота совпадает с окном
  const dark = !!message.html && night;
  $('dim').hidden = !dark;
  // скрипты запрещены песочницей, всё постороннее запрещает CSP
  const policy = `default-src 'none'; style-src 'unsafe-inline'; img-src data:${images ? ' https: http:' : ''}`;
  $('body').srcdoc = `<!doctype html><html${dark && state.settings.dark_letters ? ' class="dim"' : ''}><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="${policy}"><meta name="referrer" content="no-referrer">`
    + `<style>html{background:${paper};color-scheme:${message.html || !night ? 'light' : 'dark'}}body{margin:16px;color:${ink};font-family:Segoe UI,sans-serif;overflow-wrap:anywhere}img{max-width:100%;height:auto}${DIM}</style>`
    + (message.html ? cleanLetter(message.html) : plainLetter(message.text));
}

// тёмный фон: светлота переворачивается, цвета и картинки остаются своими
const DIM = 'html.dim{filter:invert(1) hue-rotate(180deg)}html.dim :is(img,video,[background],[style*="url("]){filter:invert(1) hue-rotate(180deg)}html.dim mark{background:#111!important;color:#fff!important}'
  + '::-webkit-scrollbar{width:11px;height:11px}::-webkit-scrollbar-thumb{background:#8886;border:3px solid transparent;background-clip:content-box;border-radius:6px}';

function dimLetter(doc) {
  $('body').classList.remove('dim');
  if (!opened || !opened.message || !opened.message.html || $('dim').hidden) return;
  if (opened.dim === undefined) opened.dim = state.settings.dark_letters && !isDarkLetter(doc);
  doc.documentElement.classList.toggle('dim', opened.dim);
  $('body').classList.toggle('dim', opened.dim);  // чёрное становится прозрачным, виден фон темы
  $('dim').setAttribute('aria-pressed', String(opened.dim));
}

// письмо, которое само нарисовано тёмным, переворачивать нельзя
function isDarkLetter(doc) {
  const view = doc.defaultView;
  let node = doc.elementFromPoint(view.innerWidth / 2, Math.min(120, view.innerHeight / 2)) || doc.body;
  for (; node; node = node.parentElement) {
    const [r, g, b, a = 1] = (view.getComputedStyle(node).backgroundColor.match(/[\d.]+/g) || [0, 0, 0, 0]).map(Number);
    if (a > 0.5) return r * 0.3 + g * 0.6 + b * 0.1 < 100;
  }
  return false;
}

/* ---------- перевод ---------- */
let languages = null;

async function loadLanguages() {
  if (languages && languages.named === lang.code) return true;
  const result = await api().translate_languages();
  if (!result.ok) { $('langText').textContent = result.error; return false; }
  languages = { ...result, named: lang.code };
  const fill = (select, codes) => select.replaceChildren(...codes.map((code) => [langName(code), code]).sort()
    .map(([name, code]) => new Option(name, code)));
  fill($('langFrom'), result.source);
  fill($('translateTo'), result.target);
  $('translateTo').value = state.settings.translate_to;
  $('autoAdd').replaceChildren(new Option('Добавить…', ''), ...[...$('langFrom').options].map((o) => new Option(o.text, o.value)));
  return true;
}

async function offerTranslation(token) {
  // текстовая копия письма часто пустая или в одну строку, сам текст в HTML
  const doc = new DOMParser().parseFromString(token.message.html, 'text/html');
  doc.querySelectorAll('style, title').forEach((node) => node.remove());
  token.language = detectLanguage(`${token.message.subject}\n${doc.body.textContent.trim() || token.message.text}`);
  $('translate').textContent = 'Перевести';
  $('translate').disabled = false;
  $('translate').hidden = token.language === state.settings.translate_to;
  if ($('translate').hidden || !state.settings.auto_languages.includes(token.language)) return;
  if (state.settings.translate_engine === 'deepl') { if (state.deepl) runTranslation(token); return; }
  const plan = await api().translate_plan(token.language, state.settings.translate_to);
  if (opened === token && plan.ok && !plan.size) runTranslation(token);
}

// переводчик на выбор: функция «тексты -> переводы» или null, если пока нельзя
async function getTranslator(token, alive) {
  const target = state.settings.translate_to;
  if (state.settings.translate_engine === 'deepl') {
    return async (texts) => {
      const result = await api().deepl_translate(texts, target);
      if (!result.ok) throw new Error(result.error);
      return result.texts;
    };
  }
  const plan = await api().translate_plan(token.language, target);
  if (!alive()) return null;
  if (!plan.ok) { $('langText').textContent = plan.error; return null; }
  if (!plan.models.length) { $('langText').textContent = 'Письмо уже на этом языке'; return null; }
  if (plan.size) {
    $('langText').textContent = `Нужно один раз скачать переводчик с серверов Mozilla: ${Math.round(plan.size / 1048576)} МБ`;
    $('langLoad').hidden = false;
    return null;
  }
  clearTimeout(engine.idle);
  await engine.prepare(plan.models);
  return (texts) => engine.translate(plan.models, texts);
}

function drawAlways(token) {
  const on = state.settings.auto_languages.includes(token.language);
  $('langAlways').hidden = false;
  $('langAlways').textContent = on ? 'Не переводить сразу' : `Всегда переводить: ${langName(token.language).toLowerCase()}`;
}

async function runTranslation(token) {
  const alive = () => opened === token && token.run === run;
  const run = token.run = {};
  $('langBar').hidden = false;
  $('langLoad').hidden = true;
  $('langAlways').hidden = true;
  $('langText').textContent = 'Готовлю переводчик…';
  if (!await loadLanguages() || !alive()) return;
  if (!token.language) token.language = 'en';
  $('langFrom').value = token.language;
  $('translate').disabled = true;
  try {
    const translator = await getTranslator(token, alive);
    if (!translator || !alive()) return;
    const [subject] = await translator([escapeText(token.message.subject)]);
    if (!alive()) return;
    $('readSubject').textContent = new DOMParser().parseFromString(subject, 'text/html').body.textContent;
    await translateBody($('body').contentDocument.body, translator, alive,
      (part) => { $('langText').textContent = `Перевожу… ${Math.round(part * 100)}%`; });
    if (!alive()) return;
    token.translated = true;
    $('translate').textContent = 'Показать оригинал';
    $('langText').textContent = state.settings.translate_engine === 'deepl' ? 'Переведено через DeepL' : 'Переведено на этом компьютере';
    drawAlways(token);
  } catch (error) {
    engine.close();
    if (alive()) $('langText').textContent = `Перевести не получилось: ${error.message}`;
  } finally {
    if (opened === token) $('translate').disabled = false;
  }
}

function showOriginal() {
  opened.run = null;
  $('readSubject').textContent = opened.message.subject;
  $('translate').textContent = 'Перевести';
  $('langBar').hidden = true;
  showBody();
}

// письмо перерисовывается заново: ждём, пока оно появится
function translateAgain(token) {
  $('body').addEventListener('load', () => { if (opened === token) runTranslation(token); }, { once: true });
  showOriginal();
}

async function downloadLanguage() {
  const token = opened;
  $('langLoad').hidden = true;
  await api().translate_download(token.language, state.settings.translate_to);
  for (;;) {
    const { busy, done, total, error } = await api().translate_progress();
    if (opened === token) $('langText').textContent = `Скачиваю… ${Math.round(done / 1048576)} из ${Math.round(total / 1048576)} МБ`;
    if (!busy) {
      if (opened !== token) return;
      if (error) { $('langText').textContent = error; $('langLoad').hidden = false; return; }
      runTranslation(token);
      return;
    }
    await new Promise((done_) => setTimeout(done_, 400));
  }
}

async function showLanguageSize() {
  const { size } = await api().translate_size();
  $('langSize').textContent = size ? `Занимают ${Math.round(size / 1048576)} МБ.` : 'Пока ничего не скачано.';
  $('langClear').hidden = !size;
}

// ссылки из письма открываются в браузере и только после показа настоящего адреса
$('body').addEventListener('load', () => {
  const doc = $('body').contentDocument;
  if (!doc) return;
  doc.addEventListener('keydown', onKey);
  const catchLink = (event) => {
    const link = event.target.closest && event.target.closest('a, area');
    if (!link) return;
    event.preventDefault();
    const url = link.getAttribute('href') || '';
    if (!/^(https?:|mailto:)/i.test(url)) return;
    ask(url, 'Открыть', () => api().open_url(url));
  };
  doc.addEventListener('click', catchLink);
  doc.addEventListener('auxclick', catchLink);
  doc.addEventListener('selectionchange', onSelect);
  if (opened && opened.message) markCode(doc, opened.message.code);
  dimLetter(doc);
});

/* ---------- события ---------- */
all('nav button').forEach((b) => b.addEventListener('click', () => showTab(b.dataset.tab)));
all('[data-go]').forEach((b) => b.addEventListener('click', () => showTab(b.dataset.go)));
all('[data-link]').forEach((b) => b.addEventListener('click', () => api().open_link(b.dataset.link)));
all('[data-bulk]').forEach((b) => b.addEventListener('click', () => act(b.dataset.bulk, [...box.selected])));
$('pickerButton').addEventListener('click', () => togglePicker($('pickerList').hidden));
document.addEventListener('click', (e) => { if (!$('picker').contains(e.target)) togglePicker(false); });
document.addEventListener('keydown', onKey);
document.addEventListener('keydown', (e) => { if (e.key === 'Escape') togglePicker(false); });
$('boxSearch').addEventListener('input', drawBoxes);
$('checkNow').addEventListener('click', () => api().check_now());
$('quit').addEventListener('click', () => api().quit_app());
all('[data-list] button').forEach((b) => b.addEventListener('click', async () => {
  const key = b.parentElement.dataset.list;
  const hidden = new Set(state.settings[key]);
  hidden.has(b.dataset.value) ? hidden.delete(b.dataset.value) : hidden.add(b.dataset.value);
  state.settings[key] = [...hidden]; // сразу, чтобы быстрые нажатия не затирали друг друга
  await save({ [key]: state.settings[key] });
  drawFolders();
}));
const catchHotkey = (id, name) => $(id).addEventListener('keydown', async (e) => {
  if (e.key === 'Tab') return;
  e.preventDefault();
  const key = e.code.replace(/^(Key|Digit)/, '');
  if (!/^([A-Z0-9]|F([1-9]|1[0-2]))$/.test(key)) return;
  const parts = [e.ctrlKey && 'Ctrl', e.altKey && 'Alt', e.shiftKey && 'Shift', e.metaKey && 'Win'].filter(Boolean);
  if (!parts.length || (parts.length === 1 && parts[0] === 'Shift')) return;
  await save({ [name]: [...parts, key].join('+') });
  e.target.blur();
  drawn = '';
  refresh();
});
catchHotkey('hotkey', 'hotkey');
catchHotkey('pasteHotkey', 'paste_hotkey');
$('reload').addEventListener('click', () => { if (!box.folders.length) openAccount(box.account); else { closeLetter(); load(true); } });
$('more').addEventListener('click', () => load(false));
$('search').addEventListener('input', () => {
  if ($('search').value.trim() || !box.query) { if (!box.query) drawRows(); return; }
  closeLetter();
  box.query = '';  // поле очистили: возвращаемся в папку
  drawFolders();
  load(true);
});
$('search').addEventListener('keydown', (e) => {
  const query = $('search').value.trim();
  if (e.key !== 'Enter' || !query || !box.account) return;
  closeLetter();
  box.query = query;
  drawFolders();
  load(true);
});
$('unsubscribe').addEventListener('click', () => { if (opened) startUnsubscribe(); });
$('trustImages').addEventListener('click', async () => {
  const token = opened;
  const address = token.message.address.toLowerCase();
  await save({ image_senders: [...new Set([...state.settings.image_senders, address])] });
  if (opened === token) $('showImages').click();
});
$('langAlways').addEventListener('click', async () => {
  const { language } = opened;
  const now = state.settings.auto_languages;
  await save({ auto_languages: now.includes(language) ? now.filter((l) => l !== language) : [...now, language] });
  if (opened && opened.language === language) drawAlways(opened);
});
$('autoAdd').addEventListener('change', (e) => {
  const code = e.target.value;
  e.target.value = '';
  if (code) save({ auto_languages: [...new Set([...state.settings.auto_languages, code])] });
});
$('deeplForm').addEventListener('submit', async (e) => {
  e.preventDefault();
  $('deeplStatus').textContent = 'Проверяю…';
  const result = await api().deepl_key($('deeplKey').value);
  $('deeplStatus').textContent = result.ok ? result.text : result.error;
  if (result.ok) $('deeplKey').value = '';
});
$('selectAll').addEventListener('change', (e) => {
  box.selected = new Set(e.target.checked ? visibleItems().map(keyOf) : []);
  drawRows();
});
$('pageSize').addEventListener('change', async (e) => {
  await save({ page_size: Number(e.target.value) });
  e.target.blur();
  closeLetter();
  load(true);
});
$('back').addEventListener('click', () => { closeLetter(); drawRows(); });
$('toTrash').addEventListener('click', () => opened && act('trash', [opened.key]));
$('toJunk').addEventListener('click', () => opened && act('junk', [opened.key]));
$('showImages').addEventListener('click', () => {
  if (!opened || !opened.message) return;
  opened.images = true;
  opened.translated ? translateAgain(opened) : showOriginal();
});
$('translate').addEventListener('click', () => {
  if (opened && opened.message) opened.translated ? showOriginal() : runTranslation(opened);
});
$('dim').addEventListener('click', () => { if (opened) { opened.dim = !opened.dim; dimLetter($('body').contentDocument); } });
$('langFrom').addEventListener('change', (e) => { if (opened) { opened.language = e.target.value; translateAgain(opened); } });
$('langLoad').addEventListener('click', downloadLanguage);
$('langClear').addEventListener('click', async () => { engine.close(); await api().translate_clear(); showLanguageSize(); });
document.querySelector('nav [data-tab=settings]').addEventListener('click', () => { loadLanguages(); showLanguageSize(); });
$('linkCancel').addEventListener('click', () => { $('linkBar').hidden = true; });
$('testPopup').addEventListener('click', () => api().test_popup());

all('[data-key]').forEach((input) => input.addEventListener('change', async () => {
  const value = input.type === 'checkbox' ? input.checked : input.type === 'number' ? Number(input.value) || 0 : input.value;
  await save({ [input.dataset.key]: value });
  if (input.dataset.key === 'language') { location.reload(); return; }
  input.blur();
  drawn = '';
  refresh();
}));

all('[data-color]').forEach((input) => input.addEventListener('input', () => applyLook({ ...state.settings, colors: formColors() })));
all('[data-color]').forEach((input) => input.addEventListener('change', () => save({ colors: formColors(), theme: 'draft' })));
$('themeForm').addEventListener('submit', (event) => {
  event.preventDefault();
  addTheme($('themeName').value.trim(), formColors());
  $('themeName').value = '';
});
$('themeExport').addEventListener('click', () => {
  const c = state.settings.colors;
  copy(`theme:${c.bg}${c.surface}${c.text}${c.accent}`);
});
$('themeLoad').addEventListener('click', async () => {
  const match = $('themeImport').value.trim().match(/^theme:(#[0-9a-f]{6})(#[0-9a-f]{6})(#[0-9a-f]{6})(#[0-9a-f]{6})$/i);
  if (!match) { $('themeMessage').textContent = 'Это не код темы'; return; }
  const [, bg, surface, text, accent] = match;
  await addTheme($('themeName').value.trim() || 'По коду', { bg, surface, text, accent });
  $('themeImport').value = '';
  $('themeMessage').textContent = 'Тема добавлена';
});

$('add').addEventListener('submit', async (event) => {
  event.preventDefault();
  $('addButton').disabled = true;
  $('message').textContent = 'Проверяю вход…';
  const result = await api().account_add($('address').value, $('password').value, $('host').value);
  $('message').textContent = result.ok ? 'Ящик подключён' : result.error;
  if (result.ok) event.target.reset();
  $('addButton').disabled = false;
  drawn = '';
  refresh();
});
$('microsoft').addEventListener('click', async () => {
  $('message').textContent = '';
  const result = await api().microsoft_start($('address').value);
  if (!result.ok) $('message').textContent = result.error;
});
