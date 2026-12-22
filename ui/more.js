'use strict';
const option = (text, value) => new Option(text, value);
const folderOption = (folder, action) => {
  const node = option(folder.name, `${action}:${folder.id}`);
  node.classList.toggle('raw', folder.role === 'custom');  // своё название папки не переводим
  return node;
};

/* ---------- коды ---------- */
const nowSeconds = () => Date.now() / 1000;

function lifeOf(item) {
  const left = item.until - nowSeconds();
  if (left <= 0) return 'Срок вышел';
  const minutes = Math.ceil(left / 60);
  return `Ещё ${minutes} мин`;
}

const answered = new Set();  // «Это вы?», на которые уже ответили

function drawCodes(codes) {
  const { accounts } = state;
  const [latest, ...earlier] = codes;
  $('hero').hidden = !latest;
  $('empty').hidden = !!latest;
  if (latest) {
    const old = latest.until < nowSeconds();
    $('hero').classList.toggle('old', old);
    $('hero').classList.toggle('link', !latest.code);
    $('heroCode').textContent = latest.code || latest.host;
    $('heroFrom').replaceChildren(el('span', 'raw', `${latest.sender} · ${latest.account} · ${when(latest.received)}`));
    $('heroLife').textContent = lifeOf(latest);
    $('heroCopy').textContent = latest.code ? 'Скопировать' : 'Подтвердить вход';
    $('heroCopy').onclick = () => (latest.code ? copy(latest.code) : api().open_url(latest.link));
    $('heroWrong').onclick = () => notCode(latest.address);
    $('heroWrong').hidden = !latest.address || !latest.code;
  } else {
    $('emptyTitle').textContent = accounts.length ? 'Жду письмо с кодом' : 'Добавьте почту';
    $('emptyText').textContent = accounts.length ? 'Как только придёт, он появится здесь.' : 'Коды из писем будут копироваться сами.';
    $('emptyAdd').hidden = accounts.length > 0;
  }
  const strange = codes.find((item) => (item.ask || item.warning) && !answered.has(item.id));
  $('askBar').hidden = !strange;
  if (strange) {
    $('askBar').firstElementChild.textContent = strange.warning || `Код от «${strange.sender}» пришёл, хотя вы его, похоже, не просили. Это вы?`;
    $('askYes').onclick = () => { answered.add(strange.id); drawCodes(codes); };
    $('askNo').onclick = () => { answered.add(strange.id); drawCodes(codes); showAdvice(strange.sender); };
  }
  $('earlierTitle').hidden = !earlier.length;
  $('list').replaceChildren(...earlier.map((item) => {
    const row = el('div', item.until < nowSeconds() ? 'row old' : 'row');
    const info = el('div', 'grow');
    info.append(el('span', 'raw', item.sender), el('span', 'sub raw', `${when(item.received)} · ${item.subject}`));
    row.append(el('span', 'code', item.code || item.host), info,
      item.code ? button('Скопировать', 'btn small', () => copy(item.code)) : button('Подтвердить вход', 'btn small', () => api().open_url(item.link)));
    return row;
  }));
}

function showAdvice(sender) {
  showTab('codes');
  const list = el('ol');
  ['Никому не говорите этот код, даже «поддержке».', 'Смените пароль на этом сервисе: зайдите на сайт сами, не по ссылке из письма.',
    'Включите там вход по приложению или ключу.', 'Если пароль такой же на других сайтах, смените его и там.'].forEach((line) => list.append(el('li', '', line)));
  $('advice').replaceChildren(el('strong', '', `Кто-то мог узнать ваш пароль от «${sender}». Что сделать:`), list,
    button('Понятно', 'btn small', () => { $('advice').hidden = true; }));
  $('advice').hidden = false;
}

async function notCode(address) {
  const result = await api().not_code(address);
  if (!result.ok) { toast(result.error); return; }
  state.settings = result.settings;
  applyLook(result.settings);
  toast('Запомнил: в письмах этого отправителя кодов нет');
  drawn = '';
  refresh();
}

setInterval(() => { if (state.settings && !$('codes').hidden) drawCodes(state.codes); }, 5000);

/* ---------- письмо ---------- */
function goTo(place) {
  if (place.advice) { showAdvice(place.advice); return; }
  showTab('mail');
  openLetter({ sender: '', address: '', date: 0, seen: true, ...place });
}

const openRow = (item) => (box.folder === '@drafts' && !box.query ? openDraft(item) : openLetter(item));

const canView = (name) => /\.(png|jpe?g|gif|webp|bmp|pdf)$/i.test(name);

function drawFiles({ item, message }) {
  $('files').replaceChildren(...message.files.flatMap((file, index) => {
    const save = button(`⤓ ${file.name} · ${Math.max(1, Math.round(file.size / 1024))} КБ`, 'btn small', async () => {
      const saved = await api().save_file(item.account, item.folder, item.uid, index);
      toast(saved.ok ? `Сохранено в «Загрузки»: ${saved.name}` : saved.error);
    });
    if (!canView(file.name)) return [save];
    const look = button('Посмотреть', 'btn small', () => viewFile(item, index, file.name));
    look.setAttribute('aria-label', `Посмотреть ${file.name}`);
    return [save, look];
  }));
}

let viewed = '';
async function viewFile(item, index, name) {
  $('viewerName').textContent = name;
  $('viewerBody').replaceChildren(el('span', '', 'Загружаю…'));
  $('viewer').hidden = false;
  $('viewerClose').focus();
  const file = await api().view_file(item.account, item.folder, item.uid, index);
  if ($('viewer').hidden) return;
  if (!file.ok) { $('viewerBody').replaceChildren(el('span', '', file.error)); return; }
  const data = Uint8Array.from(atob(file.data), (c) => c.charCodeAt(0));
  viewed = URL.createObjectURL(new Blob([data], { type: file.kind }));
  const node = el(file.kind === 'application/pdf' ? 'iframe' : 'img');
  node.src = viewed;
  if (node.alt !== undefined) node.alt = name;
  $('viewerBody').replaceChildren(node);
}

function closeViewer() {
  $('viewer').hidden = true;
  $('viewerBody').replaceChildren();
  URL.revokeObjectURL(viewed);
}
$('viewerClose').addEventListener('click', closeViewer);
document.addEventListener('keydown', (e) => { if (e.key === 'Escape' && !$('viewer').hidden) { e.stopImmediatePropagation(); closeViewer(); } }, true);

function snoozeTimes() {
  const at = (days, hour) => { const d = new Date(); d.setDate(d.getDate() + days); d.setHours(hour, 0, 0, 0); return d / 1000; };
  const toMonday = ((8 - new Date().getDay()) % 7) || 7;
  return [['На 3 часа', nowSeconds() + 3 * 3600], ['До завтра', at(1, 9)], ['До понедельника', at(toMonday, 9)], ['На неделю', at(7, 9)]];
}

function drawReader(token) {
  const { item, message } = token;
  item.address ||= message.address;
  item.sender ||= message.sender;
  item.subject ||= message.subject;
  $('replyAll').hidden = !message.reply_to || message.everyone.filter((a) => a.toLowerCase() !== item.account.toLowerCase()).length < 1;
  $('forward').hidden = false;
  $('warnBar').hidden = !message.warning || !state.settings.check_fraud;
  $('warnBar').firstElementChild.textContent = message.warning ? t(message.warning) : '';
  $('confirmBar').hidden = !message.link || token.junk;
  if (message.link) {
    $('confirmBar').firstElementChild.textContent = `Кнопка входа ведёт на ${message.link.host}`;
    $('confirmBar').lastElementChild.onclick = () => ask(message.link.url, 'Открыть', () => api().open_url(message.link.url));
  }
  $('summary').hidden = message.text.length < 500 || (state.settings.ai_kind === 'claude' && !state.ai);
  const snoozed = (state.snoozed || []).some((m) => m.message_id === message.message_id);
  $('later').hidden = !message.message_id;
  $('later').replaceChildren(option('Отложить…', ''), ...(snoozed ? [option('Вернуть сейчас', '0')] : snoozeTimes().map(([name, time]) => option(name, String(time)))));
  // папки в списке слева принадлежат выбранному ящику, а письмо могло прийти в другой
  const folders = box.folders.filter((f) => item.account === box.account && !['flagged', 'important', 'all', 'drafts', 'sent', 'category'].includes(f.role) && f.id !== item.folder && !/^role:/.test(f.id));
  const group = (label, items) => { const node = document.createElement('optgroup'); node.label = t(label); node.append(...items); return node; };
  const known = state.settings.people.includes(message.address.toLowerCase());
  $('moreActions').replaceChildren(option('Другие действия', ''), option(known ? 'Не сообщать о письмах отсюда' : 'Сообщать о письмах отсюда', 'people'),
    ...(message.code ? [option('Это не код', 'notcode')] : [option('Тут был код', 'wascode')]),
    ...(folders.length ? [group('Переместить в папку', folders.map((f) => folderOption(f, 'move'))), group('Всегда в папку', folders.map((f) => folderOption(f, 'rule')))] : []));
  $('moreActions').hidden = false;
  if (state.settings.threads && item.thread && !isMany(item.account)) drawThread(token);
}

async function drawThread(token) {
  const { item } = token;
  const result = await api().thread(item.account, item.thread);
  if (opened !== token || !result.ok || result.items.length < 2) return;
  const [summary, list] = $('thread').children;
  summary.textContent = `Вся переписка, писем: ${result.items.length}`;
  list.replaceChildren(...result.items.map((mate) => {
    const row = button('', 'letter', () => openLetter({ ...mate, account: item.account }));
    row.style.cssText = 'width:100%;background:none;border:0;text-align:left;font:inherit';
    if (mate.message_id === item.message_id) row.classList.add('unread');
    row.append(el('span', 'who', mate.sender), el('span', 'subject', mate.subject), el('time', '', mate.date ? when(mate.date) : ''));
    return row;
  }));
  $('thread').open = true;
  $('thread').hidden = false;
}

$('later').addEventListener('change', async (e) => {
  const time = Number(e.target.value);
  e.target.value = '';
  if (!opened) return;
  const { item, message } = opened;
  if (!time) { await api().unsnooze(message.message_id); } else {
    await api().snooze({ account: item.account, folder: item.folder, uid: item.uid, message_id: message.message_id, sender: message.sender,
      address: message.address, subject: message.subject, date: item.date, seen: item.seen, flagged: item.flagged, until: time });
    toast('Письмо вернётся само, когда придёт время');
  }
  closeLetter();
  await refresh();
  drawFolders();
  if (box.folder === '@later') load(true); else drawRows();
});

$('moreActions').addEventListener('change', async (e) => {
  const [name, ...rest] = e.target.value.split(':');
  const folder = rest.join(':');
  e.target.value = '';
  if (!opened) return;
  const { message, item, key } = opened;
  const address = message.address.toLowerCase();
  if (name === 'people') {
    const { people } = state.settings;
    const on = people.includes(address);
    await save({ people: on ? people.filter((p) => p !== address) : [...people, address] });
    toast(on ? 'Больше не сообщаю' : 'Сообщу, когда придёт письмо отсюда');
    if (opened) drawReader(opened);
  } else if (name === 'notcode') {
    $('readCode').hidden = true;
    await notCode(message.address);
  } else if (name === 'wascode') {
    toast('Выделите код в письме и нажмите «Это код»');
  } else if (name === 'move') {
    act(`folder:${folder}`, [key]);
  } else if (name === 'rule') {
    const rules = state.settings.folder_rules.filter((r) => !(r.account === item.account && r.sender === address));
    await save({ folder_rules: [...rules, { account: item.account, sender: address, folder, name: (box.folders.find((f) => f.id === folder) || {}).name || folder }] });
    act(`folder:${folder}`, [key]);
  }
});

function markCode(doc, code) {
  if (!code || !doc.body) return;
  // в письме код часто разбит: «481 516»
  const letters = [...code.replace(/[\s-]/g, '')].map((c) => c.replace(/[^\p{L}\d]/u, '\\$&'));
  const shape = new RegExp(`(?<![\\p{L}\\d])${letters.join('[\\s-]*')}(?![\\p{L}\\d])`, 'iu');
  const walker = doc.createTreeWalker(doc.body, NodeFilter.SHOW_TEXT);
  while (walker.nextNode()) {
    const node = walker.currentNode;
    const found = shape.exec(node.data);
    if (!found || (node.parentElement && node.parentElement.closest('style, title'))) continue;
    const range = doc.createRange();
    range.setStart(node, found.index);
    range.setEnd(node, found.index + found[0].length);
    const mark = doc.createElement('mark');
    mark.style.cssText = 'background:#ffe45c;color:#111;border-radius:4px;padding:0 3px;font-weight:700';
    range.surroundContents(mark);
    return;
  }
}

/* ---------- выделенный кусок ---------- */
let selected = '';
function onSelect() {
  const doc = $('body').contentDocument;
  selected = doc ? String(doc.getSelection()).trim() : '';
  $('selectBar').hidden = !selected || !opened;
  $('selectText').textContent = selected.length > 60 ? `${selected.slice(0, 60)}…` : selected;
  $('selectCode').hidden = !/^\S{3,64}$/.test(selected);
}

function note(text) {
  $('noteText').textContent = text;
  $('noteBar').hidden = false;
}
$('noteClose').addEventListener('click', () => { $('noteBar').hidden = true; });

$('selectTranslate').addEventListener('click', async () => {
  const text = selected;
  const token = opened;
  const from = detectLanguage(text) || token.language || 'en';
  const ready = await translateTexts(from, state.settings.translate_to, text.split('\n'), note);
  if (ready && opened === token) note(ready.join('\n'));
});

$('selectCode').addEventListener('click', async () => {
  const token = opened;
  const code = selected;
  const result = await api().was_code(token.message.address, code, token.message.code_text);
  if (!result.ok) { note(result.error); return; }
  state.settings = result.settings;
  applyLook(result.settings);
  copy(code);
  note('Запомнил. Следующие коды этого отправителя найду сам');
});

// перевести строки; если языка ещё нет, предложить скачать и продолжить
async function translateTexts(from, to, lines, say) {
  if (from === to) { say('Это уже на нужном языке'); return null; }
  say('Перевожу…');
  try {
    if (state.settings.translate_engine === 'deepl') {
      const result = await api().deepl_translate(lines.map(escapeText), to);
      if (!result.ok) { say(result.error); return null; }
      return result.texts.map(unescapeText);
    }
    let plan = await api().translate_plan(from, to);
    if (!plan.ok) { say(plan.error); return null; }
    if (plan.size) {
      say(`Скачиваю переводчик, ${Math.round(plan.size / 1048576)} МБ…`);
      await api().translate_download(from, to);
      for (;;) {
        await new Promise((done) => setTimeout(done, 400));
        const { busy, error } = await api().translate_progress();
        if (error) { say(error); return null; }
        if (!busy) break;
      }
      plan = await api().translate_plan(from, to);
    }
    clearTimeout(engine.idle);
    await engine.prepare(plan.models);
    const texts = await engine.translate(plan.models, lines.map(escapeText));
    engine.release();
    return texts.map(unescapeText);
  } catch (error) {
    engine.close();
    say(`Перевести не получилось: ${error.message}`);
    return null;
  }
}
const unescapeText = (text) => new DOMParser().parseFromString(text, 'text/html').body.textContent;

$('summary').addEventListener('click', async () => {
  const token = opened;
  note('Читаю письмо…');
  const result = await api().summary(token.message.subject, token.message.text);
  if (opened === token) note(result.ok ? result.text + (result.cut ? '\n(учтено только начало письма)' : '') : result.error);
});

/* ---------- список: сохранённое, свои папки, фильтры ---------- */
async function showCached(account, folder, request) {
  if (!state.settings.offline || !account) return;
  const saved = await api().cached(account, folder);
  if (request !== box.request || !saved.ok) return;
  if (saved.folders && !box.folders.length) { box.folders = saved.folders; drawFolders(); }
  if (saved.list) { box.items = saved.list.items; box.total = saved.list.total; box.left = 0; drawRows(); $('listStatus').textContent = 'Обновляю…'; }
}

function ownFolders() {
  if (!state.settings || !box.account) return [];
  return [{ id: '@drafts', name: 'Недописанные', role: 'own' }, ...((state.snoozed || []).length ? [{ id: '@later', name: 'Отложенные', role: 'own' }] : [])];
}

async function loadOwn(folder, request) {
  let items = [];
  if (folder === '@drafts') {
    const result = await api().drafts();
    items = result.items.map((d) => ({ id: d.id, uid: d.id, account: d.account, folder, sender: d.to || t('Без адреса'), address: d.to, subject: d.subject || d.text.slice(0, 80), date: d.saved, seen: true }));
  } else {
    items = (state.snoozed || []).filter((m) => isMany(box.account) || m.account === box.account);
  }
  if (request !== box.request) return;
  Object.assign(box, { items, total: items.length, left: 0 });
  $('more').disabled = false;
  drawRows();
}

all('[data-filter]').forEach((b) => b.addEventListener('click', () => {
  const { filter } = b.dataset;
  box.filter.has(filter) ? box.filter.delete(filter) : box.filter.add(filter);
  b.setAttribute('aria-pressed', String(box.filter.has(filter)));
  closeLetter();
  load(true);
}));

/* ---------- ящики: имя, цвет, группа, подпись ---------- */
function boxDetails(account) {
  const details = el('details');
  details.append(el('summary', '', 'Имя, цвет, группа, подпись'));
  const field = (label, key, tag = 'input', type = 'text') => {
    const wrap = el('label', 'field', label);
    const input = el(tag, 'raw');
    if (tag === 'input') input.type = type;
    input.value = account[key] || (type === 'color' ? '#4a6cf7' : '');
    input.onchange = async () => { await api().account_set(account.address, key, input.value.trim()); input.blur(); drawn = ''; refresh(); };
    wrap.append(input);
    return wrap;
  };
  const group = field('Группа', 'group');
  group.lastChild.setAttribute('list', 'groupNames');
  group.lastChild.placeholder = 'работа, магазин, личное';
  details.append(field('Имя', 'name'), field('Цвет', 'color', 'input', 'color'), group, field('Подпись в письмах', 'signature', 'textarea'));
  details.open = openCards.has(account.address);
  details.ontoggle = () => { details.open ? openCards.add(account.address) : openCards.delete(account.address); };
  return details;
}
const openCards = new Set();

/* ---------- уборка рассылок ---------- */
async function loadSenders() {
  $('cleanLoad').disabled = true;
  $('cleanStatus').textContent = 'Считаю письма…';
  const result = await api().senders(box.account || EVERYONE);
  $('cleanLoad').disabled = false;
  if (!result.ok) { $('cleanStatus').textContent = result.error; return; }
  const total = result.items.reduce((sum, item) => sum + item.count, 0);
  $('cleanStatus').textContent = result.problems.length ? `Не ответили: ${result.problems.join('; ')}` : `Отправителей: ${result.items.length}, писем: ${total}`;
  $('cleanList').replaceChildren(...result.items.slice(0, 300).map((item) => {
    const row = el('div', 'row');
    const info = el('div', 'grow');
    info.append(el('span', 'raw', item.name), el('span', 'sub raw', `${item.address}${isMany(box.account || EVERYONE) ? ` → ${item.account}` : ''}`));
    row.append(el('span', 'code', String(item.count)), info);
    const way = item.unsubscribe || {};
    if (way.kind) {
      const leave = button('Отписаться', 'btn small', async () => {
        if (way.kind === 'link') { api().open_url(way.url); return; }
        if (way.kind === 'mail') { openCompose({ account: item.account, to: way.to, subject: way.subject, text: way.body }); return; }
        if (!leave.dataset.sure) { leave.dataset.sure = '1'; leave.textContent = `Запрос уйдёт на ${way.host}. Отписаться?`; return; }
        leave.disabled = true;
        const done = await api().senders_unsubscribe(item.account, item.address);
        leave.textContent = done.ok ? 'Отписка отправлена' : 'Не получилось';
        if (!done.ok) toast(done.error);
      });
      row.append(leave);
    }
    row.append(button('Удалить все', 'btn small', () => {
      row.hidden = true;
      later(`В корзину, писем: ${item.count}`, async () => {
        const done = await api().senders_delete(item.account, item.address);
        if (done.ok) row.remove(); else { row.hidden = false; toast(done.error); }
      }, () => { row.hidden = false; });
    }));
    return row;
  }));
}
$('cleanLoad').addEventListener('click', loadSenders);

/* ---------- настройки ---------- */
const removable = (text, remove) => { const chip = button(`${text} ×`, 'btn small raw', remove); chip.setAttribute('aria-label', `Убрать ${text}`); return chip; };
const without = (list, index) => list.filter((_, i) => i !== index);

function drawExtras() {
  const { settings } = state;
  $('pasteHint').textContent = state.paste_ok === false ? 'Это сочетание занято другой программой, выберите другое' : 'Нажмите в поле, куда нужен код';
  $('pasteRow').hidden = !settings.paste_on;
  if (document.activeElement !== $('pasteHotkey')) $('pasteHotkey').value = settings.paste_hotkey;
  $('cacheSize').textContent = state.cache_size ? `Занимают ${Math.max(1, Math.round(state.cache_size / 1048576))} МБ.` : '';
  $('aiUrlRow').hidden = settings.ai_kind === 'claude';
  $('aiHint').textContent = settings.ai_kind === 'claude' ? 'Opus разбирает точнее всех, Haiku дешевле примерно в 40 раз' : 'Название модели на вашем сервере';
  $('aiKey').placeholder = state.ai ? 'Ключ сохранён' : 'Вставьте ключ';
  $('version').textContent = state.version;
  if (!$('language').options.length) {
    const own = (code) => { const name = new Intl.DisplayNames([code], { type: 'language' }).of(code); return name[0].toUpperCase() + name.slice(1); };
    $('language').replaceChildren(option('Как в системе', 'auto'), ...state.languages.map((code) => { const node = option(own(code), code); node.className = 'raw'; return node; }));
    $('language').value = settings.language;
  }
  if (!$('lockForm').contains(document.activeElement)) { $('lockKind').value = settings.lock; drawLockForm(); }
  $('lockKind').querySelector('[value=hello]').hidden = state.system !== 'windows';
  $('learnedRow').hidden = !settings.learned.length;
  $('learned').replaceChildren(...settings.learned.map((rule, i) => removable(rule.sender, () => save({ learned: without(state.settings.learned, i) }).then(drawExtras))));
  $('folderRules').replaceChildren(...settings.folder_rules.map((rule, i) => removable(`${rule.sender} → ${rule.name || rule.folder}`,
    () => save({ folder_rules: without(state.settings.folder_rules, i) }).then(drawExtras))));
  const sounds = Object.fromEntries([...$('serviceSound').options].map((o) => [o.value, o.text]));
  $('serviceRules').replaceChildren(...settings.service_rules.map((rule, i) => {
    const row = el('div', 'row');
    const info = el('div', 'grow');
    info.append(el('span', 'raw', rule.match), el('span', 'sub', `${sounds[rule.sound || '']}, ${rule.copy === true ? 'всегда копировать' : rule.copy === false ? 'не копировать' : 'копировать как обычно'}`));
    row.append(info, button('Удалить', 'btn small', () => save({ service_rules: without(state.settings.service_rules, i) }).then(drawExtras)));
    return row;
  }));
  $('templateList').replaceChildren(...settings.templates.map((item, i) => {
    const row = el('div', 'row');
    const info = el('div', 'grow raw', item.name);
    info.append(el('span', 'sub raw', item.text.slice(0, 120)));
    row.append(info, button('Удалить', 'btn small', () => save({ templates: without(state.settings.templates, i) }).then(drawExtras)));
    return row;
  }));
  $('addons').replaceChildren(...state.addons.map((addon) => {
    const row = el('label', 'row');
    const info = el('span', 'grow');
    const themes = (addon.themes || []).length;
    const codes = (addon.codes || []).length;
    info.append(el('span', 'raw', addon.name), el('span', 'sub', addon.error || `Тем: ${themes}, правил кодов: ${codes}`));
    const on = el('input', 'switch');
    on.type = 'checkbox';
    on.checked = !settings.addons_off.includes(addon.file);
    on.onchange = async () => {
      const off = state.settings.addons_off.filter((f) => f !== addon.file);
      await save({ addons_off: on.checked ? off : [...off, addon.file] });
    };
    row.append(info, on);
    return row;
  }));
  if (!$('groupNames')) { const list = el('datalist'); list.id = 'groupNames'; document.body.append(list); }
  $('groupNames').replaceChildren(...groupsOf().map((g) => option(g, g)));
}

const isColor = (text) => /^#[0-9a-f]{6}$/i.test(text);
function addonThemes() {
  return (state.addons || []).filter((a) => !state.settings.addons_off.includes(a.file)).flatMap((addon) =>
    (Array.isArray(addon.themes) ? addon.themes : []).filter((theme) => theme && theme.colors && ['bg', 'surface', 'text', 'accent'].every((k) => isColor(theme.colors[k])))
      .map((theme) => ({ id: `${addon.file}:${theme.name}`, name: String(theme.name).slice(0, 30), colors: theme.colors })));
}

$('serviceForm').addEventListener('submit', async (e) => {
  e.preventDefault();
  const copyRule = { yes: true, no: false }[$('serviceCopy').value];
  const rule = { match: $('serviceMatch').value.trim(), sound: $('serviceSound').value, ...(copyRule === undefined ? {} : { copy: copyRule }) };
  if (!rule.match) return;
  await save({ service_rules: [...state.settings.service_rules.filter((r) => r.match !== rule.match), rule] });
  e.target.reset();
  drawExtras();
});
$('peopleForm').addEventListener('submit', async (e) => {
  e.preventDefault();
  const name = $('peopleNew').value.trim().toLowerCase();
  if (name) await save({ people: [...new Set([...state.settings.people, name])] });
  $('peopleNew').value = '';
});
$('templateForm').addEventListener('submit', async (e) => {
  e.preventDefault();
  const item = { name: $('templateName').value.trim(), text: $('templateText').value };
  await save({ templates: [...state.settings.templates.filter((x) => x.name !== item.name), item] });
  e.target.reset();
  drawExtras();
});
$('aiForm').addEventListener('submit', async (e) => {
  e.preventDefault();
  const result = await api().ai_key($('aiKey').value);
  $('aiStatus').textContent = result.ok ? result.text : result.error;
  $('aiKey').value = '';
  drawn = '';
  refresh();
});
$('addonsOpen').addEventListener('click', () => api().addons_folder());
document.querySelector('nav [data-tab=look]').addEventListener('click', drawLook);

/* замок */
function drawLockForm() {
  $('lockOldField').hidden = state.settings.lock !== 'password';
  $('lockNewField').hidden = $('lockKind').value !== 'password';
}
$('lockKind').addEventListener('change', drawLockForm);
$('lockForm').addEventListener('submit', async (e) => {
  e.preventDefault();
  $('lockStatus').textContent = 'Проверяю…';
  const result = await api().lock_set($('lockKind').value, $('lockNew').value, $('lockOld').value);
  $('lockStatus').textContent = result.ok ? 'Готово' : result.error;
  $('lockNew').value = $('lockOld').value = '';
  document.activeElement.blur();
  drawn = '';
  refresh();
});

let lockShown = false;
async function showLock() {
  if (lockShown) return;
  lockShown = true;
  const { kind } = await api().lock_state();
  $('lockPassword').hidden = kind !== 'password';
  $('lockPassword').value = $('lockError').textContent = '';
  $('lock').hidden = false;
  if (kind === 'password') $('lockPassword').focus(); else tryUnlock();
}
async function tryUnlock() {
  $('lockOpen').disabled = true;
  const result = await api().unlock($('lockPassword').value);
  $('lockOpen').disabled = false;
  $('lockPassword').value = '';
  if (!result.ok) { $('lockError').textContent = result.error; return; }
  $('lock').hidden = true;
  lockShown = false;
  await begin();
}
$('lock').addEventListener('submit', (e) => { e.preventDefault(); tryUnlock(); });

/* перенос */
$('moveExport').addEventListener('click', async () => {
  $('moveStatus').textContent = 'Шифрую…';
  const result = await api().export($('movePassword').value);
  $('moveStatus').textContent = result.ok ? `Сохранено в «Загрузки»: ${result.name}` : result.error;
  if (result.ok) $('movePassword').value = '';
});
$('moveImport').addEventListener('click', async () => {
  const [file] = $('moveFile').files;
  if (!file) { $('moveStatus').textContent = 'Сначала выберите файл'; return; }
  $('moveStatus').textContent = 'Проверяю…';
  const result = await api().import(await toBase64(file), $('movePassword').value);
  if (!result.ok) { $('moveStatus').textContent = result.error; return; }
  $('moveForm').reset();
  $('moveStatus').textContent = `Готово, ящиков: ${result.count}`;
  setTimeout(() => location.reload(), 800);
});

/* обновление */
$('update').addEventListener('click', async () => {
  const say = (text) => { $('updateStatus').textContent = text; };
  if ($('update').dataset.ready) {
    say('Скачиваю новую версию…');
    const result = await api().update_install();
    say(result.ok ? 'Запускаю установку, программа сейчас перезапустится' : result.error);
    return;
  }
  say('Проверяю…');
  const result = await api().update_check();
  if (!result.ok) { say(result.error); return; }
  if (!result.newer) { say('У вас самая новая версия'); return; }
  if (state.system !== 'windows') { say(`Вышла версия ${result.latest}`); api().open_url(result.page); return; }
  say(`Вышла версия ${result.latest}`);
  $('update').dataset.ready = '1';
  $('update').textContent = 'Установить';
});

/* ---------- где взять пароль ---------- */
const GUIDES = [
  ['gmail', 'Gmail', ['Включите двухэтапную аутентификацию в аккаунте Google.', 'Откройте страницу паролей приложений кнопкой ниже.', 'Введите любое название, например «Почта», и нажмите «Создать».', 'Скопируйте 16 букв и вставьте их сюда.']],
  ['mailru', 'Mail.ru', ['Откройте страницу паролей для внешних приложений кнопкой ниже.', 'Нажмите «Добавить» и придумайте название.', 'Выберите доступ «Полный доступ к Почте».', 'Скопируйте пароль и вставьте его сюда.']],
  ['yandex', 'Яндекс', ['В настройках Яндекс Почты откройте «Почтовые программы» и разрешите доступ по IMAP.', 'Откройте страницу паролей приложений кнопкой ниже.', 'Выберите «Почта» и создайте пароль.', 'Скопируйте пароль и вставьте его сюда.']],
  ['outlook', 'Outlook', ['Пароль не нужен: вход идёт через сайт Microsoft.', 'Один раз понадобится Microsoft Client ID, как его получить, написано в конце настроек.', 'Введите адрес и нажмите «Войти через Microsoft».']],
  ['yahoo', 'Yahoo', ['Откройте безопасность аккаунта кнопкой ниже.', 'Нажмите «Создать пароль приложения» и придумайте название.', 'Скопируйте пароль и вставьте его сюда.']],
  ['icloud', 'iCloud', ['Включите двухфакторную аутентификацию Apple.', 'Откройте аккаунт Apple кнопкой ниже, раздел «Вход и безопасность».', 'Выберите «Пароли приложений» и создайте пароль.', 'Скопируйте пароль и вставьте его сюда.']],
  ['rambler', 'Rambler', ['В настройках почты Rambler, раздел «Программы», разрешите почтовые клиенты.', 'Используйте обычный пароль от почты.']],
  ['other', 'Другая почта', ['Найдите в настройках почты пароль приложения или доступ по IMAP.', 'Если программа не узнает сервер сама, впишите IMAP-сервер, например imap.site.ru.']],
];

function drawGuide(place, id) {
  const [, , steps] = GUIDES.find(([name]) => name === id);
  const list = el('ol');
  steps.forEach((step) => list.append(el('li', '', step)));
  place.replaceChildren(list);
  if (!['outlook', 'other'].includes(id)) place.append(button('Открыть страницу', 'btn small', () => api().open_link(id)));
}

function guideButtons(names, place) {
  const pick = (id) => { [...names.children].forEach((b) => b.setAttribute('aria-pressed', String(b.dataset.id === id))); drawGuide(place, id); };
  names.replaceChildren(...GUIDES.map(([id, name]) => { const b = button(name, 'btn small', () => pick(id)); b.dataset.id = id; b.setAttribute('aria-pressed', 'false'); return b; }));
}
guideButtons($('guideNames'), $('guide'));

/* ---------- первый запуск ---------- */
function toggleRow(label, hint, key) {
  const row = el('label', 'row');
  const text = el('span', 'grow', label);
  if (hint) text.append(el('span', 'sub', hint));
  const input = el('input', 'switch');
  input.type = 'checkbox';
  input.checked = state.settings[key];
  input.onchange = () => save({ [key]: input.checked });
  row.append(text, input);
  return row;
}

function choices(options, key, after) {
  const wrap = el('div', 'chips');
  const show = () => [...wrap.children].forEach((b) => b.setAttribute('aria-pressed', String(b.dataset.value === String(state.settings[key]))));
  wrap.append(...options.map(([value, name, extra]) => {
    const b = button(name, 'btn', async () => { await save({ [key]: value, ...extra }); show(); if (after) after(); });
    b.dataset.value = value;
    return b;
  }));
  show();
  return wrap;
}

const WELCOME = [
  () => {
    const own = (code) => { const name = new Intl.DisplayNames([code], { type: 'language' }).of(code); return name[0].toUpperCase() + name.slice(1); };
    const languages = choices(state.languages.map((code) => [code, own(code)]), 'language', () => { sessionStorage.setItem('welcome', '0'); location.reload(); });
    languages.classList.add('raw');
    if (state.settings.language === 'auto') [...languages.children].forEach((b) => b.setAttribute('aria-pressed', String(b.dataset.value === state.language)));
    const looks = ['mono', 'paper', 'graphite', 'ocean', 'forest', 'cherry'].map((id) => THEMES.find((x) => x.id === id));
    return [el('h1', '', 'Коды из писем копируются сами'), el('p', '', 'Настроим за минуту. Всё это потом можно поменять.'),
      el('strong', '', 'Язык'), languages, el('strong', '', 'Цвета'), choices(looks.map((x) => [x.id, x.name, { colors: x.colors }]), 'theme')];
  },
  () => [el('h1', '', 'Что делать, когда пришёл код'),
    toggleRow('Копировать код сразу', 'Остаётся нажать Ctrl+V', 'auto_copy'), toggleRow('Показать окошко в углу', '', 'popup'), toggleRow('Со звуком', '', 'sound'),
    toggleRow('Вставлять код клавишей', `${state.settings.paste_hotkey} впечатает код прямо в поле на сайте`, 'paste_on'),
    el('strong', '', 'Как узнавать о письмах'), choices([['push', 'Мгновенно'], ['poll', 'По времени']], 'receive'),
    toggleRow('Запускать вместе с компьютером', 'Стартует свёрнутой в трей', 'autostart')],
  () => {
    const names = el('div', 'chips');
    const guide = el('div');
    guide.id = 'welcomeGuide';
    guideButtons(names, guide);
    const form = el('form');
    const field = (label, type, id) => { const wrap = el('label', 'field', label); const input = el('input'); input.type = type; input.id = id; input.autocomplete = 'off'; wrap.append(input); return wrap; };
    const status = el('span');
    status.setAttribute('role', 'status');
    const add = el('button', 'btn solid', 'Подключить');
    const line = el('div', 'actions wide');
    line.append(add, status);
    form.append(field('Адрес почты', 'email', 'welcomeAddress'), field('Пароль приложения', 'password', 'welcomePassword'), line);
    form.onsubmit = async (e) => {
      e.preventDefault();
      add.disabled = true;
      status.textContent = 'Проверяю вход…';
      const result = await api().account_add($('welcomeAddress').value, $('welcomePassword').value, '');
      add.disabled = false;
      status.textContent = result.ok ? 'Ящик подключён, можно добавить ещё' : result.error;
      if (result.ok) { form.reset(); drawn = ''; refresh(); }
    };
    return [el('h1', '', 'Подключите почту'), el('p', '', 'Нужен не обычный пароль, а отдельный пароль приложения. Выберите свою почту, покажу по шагам.'), names, guide, form];
  },
  () => [el('h1', '', 'Готово'),
    el('p', '', `Программа живёт в трее, у часов. ${state.settings.hotkey}: сразу проверить почту и скопировать свежий код.`),
    el('p', '', 'Пароли лежат зашифрованными на этом компьютере и никуда не отправляются.'),
    button('Показать пробное окошко', 'btn', () => api().test_popup())],
];

function showWelcome(step) {
  sessionStorage.setItem('welcome', String(step));
  $('welcomeBody').replaceChildren(el('div', 'steps', `Шаг ${step + 1} из ${WELCOME.length}`), ...WELCOME[step]());
  $('welcomeBody').className = 'sheet';
  const last = step === WELCOME.length - 1;
  const finish = async () => { await save({ onboarded: true }); sessionStorage.removeItem('welcome'); $('welcome').hidden = true; showTab(state.accounts.length ? 'mail' : 'boxes'); };
  $('welcomeButtons').replaceChildren(...(step ? [button('Назад', 'btn', () => showWelcome(step - 1))] : []),
    button(last ? 'Начать' : 'Дальше', 'btn solid', last ? finish : () => showWelcome(step + 1)), ...(last ? [] : [button('Пропустить', 'btn', finish)]));
  $('welcome').hidden = false;
}
$('welcomeAgain').addEventListener('click', () => showWelcome(0));

/* ---------- запуск ---------- */
async function begin() {
  await refresh();
  if (!state.settings) return;  // заперто
  const start = state.accounts.length ? state.settings.start_tab : 'boxes';
  const shown = ['mail', 'codes', 'boxes'].filter((tab) => !state.settings.hidden_tabs.includes(tab));
  if (all('main > section').every((s) => s.hidden || s.id === 'mail') && !opened) showTab(shown.includes(start) ? start : shown[0] || 'settings');
  if (!state.settings.onboarded && (!state.accounts.length || sessionStorage.getItem('welcome'))) showWelcome(Number(sessionStorage.getItem('welcome') || 0));
}

(async function start() {
  while (!(window.pywebview && window.pywebview.api && window.pywebview.api.state)) await new Promise((done) => setTimeout(done, 50));
  const { look, language } = await api().lock_state();
  await setLanguage(language);
  if (look) { const { bg, surface, text, accent } = look.colors; Object.entries({ bg, surface, text, accent }).forEach(([k, v]) => document.documentElement.style.setProperty(`--${k}`, v)); }
  await begin();
  setInterval(refresh, 1500);
})();
