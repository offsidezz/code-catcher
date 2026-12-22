'use strict';
/* Перевод письма прямо в окне: движок Bergamot работает в отдельном потоке. */
const MODELS_URL = 'models/';

const langName = (code) => {
  const name = new Intl.DisplayNames([lang.code], { type: 'language' }).of(code);
  return name[0].toUpperCase() + name.slice(1);
};

/* ---------- на каком языке письмо ---------- */
const COMMON_WORDS = {
  en: 'the of to in is a and you your for with this that are from have will our can been not please',
  es: 'de la en y el los las que para con una por del su tu más nuestro nuestras está son tus como ya fin año al se es lo hola gracias código cuenta correo compra pedido',
  pt: 'de a o e os não para com uma por seu sua você mais dos das em são está foi ao pela como no na ao olá obrigado código conta',
  fr: 'de la et le les des vous votre pour avec une est dans sur nous que pas du vos cette être au en un compte bonjour merci',
  de: 'im von der die das und ihr ihre für mit ist nicht sie wir ein eine auf den dem zu haben',
  it: 'di la e il che per con una del della sono tuo tua non gli più questo nella alla ti hai ciao grazie codice conto',
  pl: 'nie się jest na do że twoje oraz dla przez jak lub ze twój być aby został i w',
  cs: 'je na že se pro vaše jsme není nebo jako by vás aby jsou která jsem k',
  nl: 'de het een van en in je voor met niet uw zijn op wij dat aan ook deze wordt naar',
  tr: 've bir için bu ile olarak daha çok değil hesap sizin en olan gibi size',
  ro: 'și este pentru cu nu din sau care mai sunt dvs prin către vă fi',
  sv: 'och att det som är för med du din inte av den till har kan ditt vi',
  id: 'yang dan untuk dengan anda ini tidak dari akan kami pada adalah di',
  vi: 'và của bạn cho không được này với các là có trong đã để',
};
const WORD_SETS = Object.entries(COMMON_WORDS).map(([code, words]) => [code, new Set(words.split(' '))]);

function detectLanguage(text) {
  const sample = text.slice(0, 6000).toLowerCase();
  const count = (pattern) => (sample.match(pattern) || []).length;
  const letters = count(/\p{L}/gu);
  if (letters < 8) return '';
  const scripts = { ja: count(/[\u3040-\u30ff]/g), ko: count(/[\uac00-\ud7af]/g), 'zh-Hans': count(/[\u4e00-\u9fff]/g),
    ar: count(/[\u0600-\u06ff]/g), he: count(/[\u0590-\u05ff]/g), el: count(/[\u0370-\u03ff]/g), th: count(/[\u0e00-\u0e7f]/g), hi: count(/[\u0900-\u097f]/g) };
  if (scripts.ja > letters * 0.1) return 'ja';
  const script = Object.keys(scripts).find((code) => scripts[code] > letters * 0.3);
  if (script) return script;
  if (count(/[\u0400-\u04ff]/g) > letters * 0.4) {
    if (count(/[іїєґ]/g) > letters * 0.01) return count(/ў/g) ? 'be' : 'uk';
    return 'ru';
  }
  const words = sample.match(/\p{L}+/gu) || [];
  const scores = WORD_SETS.map(([code, set]) => [words.filter((w) => set.has(w)).length, code]).sort((a, b) => b[0] - a[0]);
  return scores[0][0] ? scores[0][1] : '';
}

/* ---------- движок ---------- */
const engine = {
  worker: null, waiting: new Map(), number: 0, loaded: new Set(), idle: 0,

  call(name, ...args) {
    return new Promise((resolve, reject) => {
      const id = ++this.number;
      this.waiting.set(id, { resolve, reject });
      this.worker.postMessage({ id, name, args });
    });
  },

  async open() {
    clearTimeout(this.idle);
    if (this.worker) return this.starting;
    this.worker = new Worker('translator/translator-worker.js');
    this.worker.onmessage = ({ data: { id, result, error } }) => {
      const wait = this.waiting.get(id);
      this.waiting.delete(id);
      if (wait) error ? wait.reject(new Error(error.message)) : wait.resolve(result);
    };
    this.worker.onerror = () => this.close();
    this.starting = this.call('initialize', {});
    return this.starting;
  },

  // движок с моделями занимает сотни МБ: убираем, когда перестали переводить
  release() {
    clearTimeout(this.idle);
    this.idle = setTimeout(() => this.close(), 60000);
  },

  close() {
    if (this.worker) this.worker.terminate();
    this.waiting.forEach(({ reject }) => reject(new Error('Переводчик остановлен')));
    this.waiting.clear();
    this.loaded.clear();
    this.worker = null;
  },

  async prepare(models) {
    await this.open();
    const wanted = new Set(models.map((m) => m.folder));
    for (const folder of [...this.loaded].filter((f) => !wanted.has(f))) {
      const [from, to] = this.pairs[folder];
      await this.call('freeTranslationModel', { from, to });
      this.loaded.delete(folder);
    }
    for (const { from, to, folder, files } of models.filter((m) => !this.loaded.has(m.folder))) {
      const file = async (name) => {
        const response = await fetch(`${MODELS_URL}${folder}/${name}`);
        if (!response.ok) throw new Error('Файлы переводчика не читаются');
        return response.arrayBuffer();
      };
      await this.call('loadTranslationModel', { from, to }, {
        model: await file(files.model), shortlist: await file(files.lex), vocabs: await Promise.all(files.vocabs.map(file)),
      });
      this.pairs[folder] = [from, to];
      this.loaded.add(folder);
    }
  },
  pairs: {},

  async translate(models, texts) {
    const result = await this.call('translate', { models: models.map(({ from, to }) => ({ from, to })), texts: texts.map((text) => ({ text, html: true })) });
    return result.map((r) => r.target.text);
  },
};

/* ---------- письмо по кускам ---------- */
const SKIP_TAGS = new Set(['STYLE', 'SCRIPT', 'TITLE', 'TEXTAREA', 'SELECT', 'CODE', 'SVG', 'svg']);

// кусок: подряд идущие слова и строчные теги (ссылки, жирный) внутри одного блока
function findPieces(root) {
  const view = root.ownerDocument.defaultView;
  const pieces = [];
  const inline = (node) => {
    if (node.nodeType === Node.TEXT_NODE) return true;
    if (node.nodeType !== Node.ELEMENT_NODE || node.tagName === 'BR' || SKIP_TAGS.has(node.tagName)) return false;
    return view.getComputedStyle(node).display === 'inline' && [...node.childNodes].every(inline);
  };
  const walk = (parent) => {
    let run = [];
    const flush = () => {
      if (/\p{L}{2}/u.test(run.map((n) => n.textContent).join(''))) pieces.push(run);
      run = [];
    };
    for (const node of [...parent.childNodes]) {
      if (node.nodeType === Node.COMMENT_NODE) continue;
      if (inline(node)) { run.push(node); continue; }
      flush();
      // невидимое не переводим
      if (node.nodeType === Node.ELEMENT_NODE && !SKIP_TAGS.has(node.tagName) && view.getComputedStyle(node).display !== 'none') walk(node);
    }
    flush();
  };
  walk(root);
  return pieces;
}

const escapeText = (text) => text.replace(/\s+/g, ' ').replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');

// движок видит только пустые теги с номерами, настоящие ссылки и стили остаются у нас
function packPiece(nodes) {
  const originals = [];
  const pack = (node) => {
    if (node.nodeType === Node.TEXT_NODE) return escapeText(node.data);
    if (node.nodeType !== Node.ELEMENT_NODE) return '';
    const number = originals.push(node) - 1;
    return `<b id="${number}">${[...node.childNodes].map(pack).join('')}</b>`;
  };
  return { html: nodes.map(pack).join('').trim(), originals };
}

function unpackPiece(nodes, originals, translated) {
  const doc = nodes[0].ownerDocument;
  const parsed = new DOMParser().parseFromString(translated, 'text/html').body;
  const used = new Set();
  const build = (node) => {
    if (node.nodeType === Node.TEXT_NODE) return [doc.createTextNode(node.data)];
    const children = [...node.childNodes].flatMap(build);
    const number = Number(node.id);
    const original = node.id ? originals[number] : null;
    if (!original) return children;
    const copy = original.cloneNode(false);
    copy.append(...children);
    used.add(number);
    return [copy];
  };
  const result = [...parsed.childNodes].flatMap(build);
  // картинку движок мог потерять: возвращаем её в конец куска
  originals.forEach((node, number) => { if (!used.has(number) && node.tagName === 'IMG') result.push(node.cloneNode(false)); });
  const edge = (node, side) => node.nodeType === Node.TEXT_NODE && (side ? /\s$/ : /^\s/).test(node.data) ? ' ' : '';
  nodes[0].before(edge(nodes[0], 0), ...result, edge(nodes[nodes.length - 1], 1));
  nodes.forEach((node) => node.remove());
}

// alive() становится ложным, когда письмо закрыли
async function translateBody(body, translator, alive, onProgress) {
  const pieces = findPieces(body);
  for (let i = 0; i < pieces.length && alive(); i += 6) {
    const part = pieces.slice(i, i + 6);
    const packed = part.map(packPiece);
    const texts = await translator(packed.map((p) => p.html));
    if (!alive()) return;
    part.forEach((nodes, k) => unpackPiece(nodes, packed[k].originals, texts[k]));
    onProgress(Math.min(1, (i + 6) / pieces.length));
  }
}
