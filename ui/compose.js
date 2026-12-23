'use strict';
/* Новое письмо, ответ, пересылка, черновики, вложения и отмена. */
let draft = null;       // открытое письмо
let draftFiles = [];    // [{name, data}] в base64
let draftTimer;

/* ---------- отмена ---------- */
let pending = null;  // действие, которое ещё можно отменить

function later(text, run, back) {
  if (pending) pending.finish();
  let left = state.settings.undo_seconds;
  const done = { finished: null };
  const stop = () => { clearInterval(done.timer); if (pending === done) { pending = null; $('undoBar').hidden = true; } };
  done.finish = () => { stop(); done.finished ||= Promise.resolve(run()); return done.finished; };
  if (!left) return done.finish();
  pending = done;
  const show = () => { $('undoText').textContent = `${t(text)} · ${left}`; };
  show();
  $('undoBar').hidden = false;
  $('undo').onclick = () => { stop(); back(); };
  done.timer = setInterval(() => { left -= 1; if (left <= 0) done.finish(); else show(); }, 1000);
  return undefined;
}

// окно закрывают: доделать отложенное и сохранить черновик
async function flushPending() {
  try {
    await saveDraft();
    if (pending) await pending.finish();
  } finally {
    api().bye();
  }
}

/* ---------- окно письма ---------- */
const newId = () => crypto.randomUUID();
const signatureOf = (address) => (state.accounts.find((a) => a.address === address) || {}).signature || '';
const withSignature = (text, address) => { const sign = signatureOf(address); return sign ? `${text}\n\n${sign}` : text; };

function defaultAccount() {
  if (box.account && !isMany(box.account)) return box.account;
  return (state.accounts[0] || {}).address || '';
}

async function openCompose(fields, files = []) {
  if (!state.accounts.length) { showTab('boxes'); toast('Сначала добавьте ящик'); return; }
  await saveDraft();
  const account = fields.account || defaultAccount();
  draft = { id: newId(), title: 'Новое письмо', to: '', cc: '', bcc: '', subject: '', text: '', quote: '', forward: null, reply_id: '', references: '', ...fields, account };
  if (!fields.id) draft.text = withSignature(draft.text, account);
  draftFiles = files;
  $('composeTitle').textContent = draft.title;
  $('composeFrom').replaceChildren(...state.accounts.map((a) => new Option(a.name ? `${a.name} <${a.address}>` : a.address, a.address)));
  $('composeFrom').value = account;
  for (const key of ['to', 'cc', 'bcc', 'subject', 'text']) $(FIELD[key]).value = draft[key];
  $('composeQuoteBox').hidden = !draft.quote;
  $('composeQuote').checked = !draft.noQuote;
  $('composeStatus').textContent = $('composeSaved').textContent = '';
  $('composeTemplate').replaceChildren(new Option('Шаблон…', ''), ...state.settings.templates.map((item, index) => new Option(item.name, String(index))));
  $('composeTemplate').hidden = !state.settings.templates.length;
  $('composeTranslate').hidden = !draft.language;
  $('composeTranslate').textContent = draft.original ? 'Вернуть мой текст' : draft.language ? `Перевести: ${langName(draft.language).toLowerCase()}` : '';
  draft.clean = JSON.stringify(readForm());
  drawDraftFiles();
  $('compose').hidden = false;
  const text = $('composeText');
  if (draft.to) { text.focus(); text.setSelectionRange(0, 0); } else $('composeTo').focus();
}

const FIELD = { to: 'composeTo', cc: 'composeCc', bcc: 'composeBcc', subject: 'composeSubject', text: 'composeText' };

function readForm() {
  const values = Object.fromEntries(Object.entries(FIELD).map(([key, id]) => [key, $(id).value]));
  return { ...values, account: $('composeFrom').value, noQuote: !$('composeQuote').checked };
}

function drawDraftFiles() {
  const chips = draftFiles.map((file, index) => {
    const chip = button(`${file.name} ×`, 'btn small raw', () => { draftFiles.splice(index, 1); draft.filesChanged = true; drawDraftFiles(); touchDraft(); });
    chip.setAttribute('aria-label', `Убрать ${file.name}`);
    return chip;
  });
  if (draft.forward && draft.forward.names) draft.forward.names.forEach((name) => chips.push(el('span', 'count raw', `📎 ${name}`)));
  $('composeFiles').replaceChildren(...chips);
}

function touchDraft() {
  clearTimeout(draftTimer);
  draftTimer = setTimeout(saveDraft, 800);
}

// черновик пишется сам, пока человек печатает
async function saveDraft() {
  clearTimeout(draftTimer);
  if (!draft || draft.sending) return;
  const form = readForm();
  const now = JSON.stringify(form);
  if (now === draft.clean && !draft.filesChanged) return;
  const current = draft;
  Object.assign(current, form, { clean: now });
  const { clean, filesChanged, sending, ...plain } = current;
  current.filesChanged = false;
  const result = await api().draft_save(plain, filesChanged ? draftFiles : null);
  if (draft === current) $('composeSaved').textContent = result.ok ? 'Черновик сохранён' : result.error;
  if (box.folder === '@drafts') load(true);
}

async function closeCompose() {
  await saveDraft();
  $('compose').hidden = true;
  draft = null;
}

const toBase64 = (file) => new Promise((resolve, reject) => {
  const reader = new FileReader();
  reader.onload = () => resolve(reader.result.slice(reader.result.indexOf(',') + 1));
  reader.onerror = () => reject(reader.error);
  reader.readAsDataURL(file);
});

async function attach(files) {
  const size = [...files].reduce((sum, file) => sum + file.size, 0) + draftFiles.reduce((sum, file) => sum + file.data.length * 0.75, 0);
  if (size > 25 * 1048576) { $('composeStatus').textContent = 'Вложения больше 25 МБ: почта такое не примет'; return; }
  const current = draft;
  const ready = await Promise.all([...files].map(async (file) => ({ name: file.name, data: await toBase64(file) })));
  if (!current || draft !== current) return;  // письмо уже свернули
  draftFiles.push(...ready);
  draft.filesChanged = true;
  drawDraftFiles();
  touchDraft();
}

let sending = false;  // второе нажатие, пока первое сохраняет черновик, отправило бы письмо дважды
async function sendDraft() {
  if (!draft || sending) return;
  const current = draft;  // пока черновик сохраняется, окно могут свернуть
  const form = readForm();
  if (![form.to, form.cc, form.bcc].some((line) => line.trim())) { $('composeStatus').textContent = 'Напишите, кому письмо'; return; }
  if (!form.text.trim() && !draftFiles.length && !draft.forward) { $('composeStatus').textContent = 'Напишите текст'; return; }
  const files = draftFiles;
  draft.filesChanged = draft.filesChanged || !!files.length;
  draft.clean = '';
  sending = true;
  try { await saveDraft(); } finally { sending = false; }  // пока письмо не ушло, оно лежит в черновиках
  const letter = { ...current, ...form, files };
  letter.text = form.noQuote || !current.quote ? form.text : `${form.text}\n\n${current.quote}`;
  const saved = { ...current, ...form };
  $('compose').hidden = true;
  draft = null;
  later('Письмо отправится через несколько секунд', async () => {
    toast('Отправляю…');
    const result = await api().send(letter);
    if (!result.ok) {
      toast(`Не отправлено: ${result.error}`);
      if (!draft) { await openCompose(saved, files); $('composeStatus').textContent = result.error; }
      return;
    }
    await api().draft_delete(letter.id);
    toast('Письмо отправлено');
    if (box.folder === '@drafts') load(true);
  }, () => openCompose(saved, files));
}

/* ---------- ответ и пересылка ---------- */
const reSubject = (subject) => (/^re:/i.test(subject) ? subject : `Re: ${subject}`);
const quoteOf = ({ item, message }) => `${message.sender} <${message.address}>, ${new Date((item.date || 0) * 1000).toLocaleString(lang.code)}:\n${message.text.split('\n').map((l) => `> ${l}`).join('\n')}`;

function startReply(everyone) {
  const { item, message } = opened;
  const own = item.account.toLowerCase();
  const others = [...new Set(message.everyone.map((a) => a.toLowerCase()))].filter((a) => a !== own && a !== message.reply_to.toLowerCase());
  openCompose({
    title: 'Ответ', account: item.account, to: message.reply_to, cc: everyone ? others.join(', ') : '', subject: reSubject(message.subject),
    quote: quoteOf(opened), reply_id: message.message_id, references: message.references,
    language: opened.language && opened.language !== state.settings.translate_to ? opened.language : '',
  });
}

function startForward() {
  const { item, message } = opened;
  openCompose({
    title: 'Переслать', account: item.account, subject: /^fwd?:/i.test(message.subject) ? message.subject : `Fwd: ${message.subject}`,
    text: `\n\n---------- Fwd ----------\n${message.sender} <${message.address}>\n${message.subject}\n\n${message.text}`,
    forward: message.files.length ? { account: item.account, folder: item.folder, uid: item.uid, names: message.files.map((f) => f.name) } : null,
  });
}

async function openDraft(item) {
  const result = await api().draft_open(item.id);
  if (result.ok && result.draft) openCompose(result.draft, result.files || []);
}

// ответ пишется на своём языке и переводится на язык собеседника
async function translateDraft() {
  const current = draft;
  if (current.original) {
    $('composeText').value = current.original;
    current.original = '';
    $('composeTranslate').textContent = `Перевести: ${langName(current.language).toLowerCase()}`;
    touchDraft();
    return;
  }
  const text = $('composeText').value;
  const say = (line) => { $('composeStatus').textContent = line; };
  const from = detectLanguage(text) || state.settings.translate_to;
  const ready = await translateTexts(from, current.language, text.split('\n'), say);
  if (!ready || draft !== current) return;
  current.original = text;
  $('composeText').value = ready.join('\n');
  $('composeTranslate').textContent = 'Вернуть мой текст';
  say('Переведено. Проверьте перед отправкой');
  touchDraft();
}

$('write').addEventListener('click', () => openCompose({}));
$('reply').addEventListener('click', () => startReply(false));
$('replyAll').addEventListener('click', () => startReply(true));
$('forward').addEventListener('click', startForward);
$('compose').addEventListener('submit', (e) => { e.preventDefault(); sendDraft(); });
$('compose').addEventListener('input', (e) => { if (e.target.id !== 'composePick') touchDraft(); });
$('composeClose').addEventListener('click', closeCompose);
$('composeAttach').addEventListener('click', () => $('composePick').click());
$('composePick').addEventListener('change', async (e) => { await attach(e.target.files); e.target.value = ''; });
$('compose').addEventListener('dragover', (e) => e.preventDefault());
$('compose').addEventListener('drop', (e) => { if (e.dataTransfer.files.length) { e.preventDefault(); attach(e.dataTransfer.files); } });
$('composeTemplate').addEventListener('change', (e) => {
  const item = state.settings.templates[Number(e.target.value)];
  if (e.target.value && item) {
    const text = $('composeText');
    text.setRangeText(item.text, text.selectionStart, text.selectionEnd, 'end');
    text.focus();
    touchDraft();
  }
  e.target.value = '';
});
$('composeFrom').addEventListener('change', (e) => {
  const old = signatureOf(draft.account);
  const text = $('composeText');
  if (old && text.value.includes(old)) text.value = text.value.replace(old, () => signatureOf(e.target.value));
  else text.value = withSignature(text.value, e.target.value);
  draft.account = e.target.value;
});
$('composeTranslate').addEventListener('click', translateDraft);
$('composeDelete').addEventListener('click', async () => {
  const saved = { ...draft, ...readForm() };
  const files = draftFiles;
  $('compose').hidden = true;
  clearTimeout(draftTimer);
  draft = null;
  later('Черновик удалён', async () => { await api().draft_delete(saved.id); if (box.folder === '@drafts') load(true); }, () => openCompose(saved, files));
});
