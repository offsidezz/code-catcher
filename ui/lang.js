'use strict';
/* Язык окна. Тексты в коде русские; наблюдатель меняет их на выбранный язык до того, как их нарисуют. */
const lang = { code: 'ru', exact: {}, patterns: [], done: new WeakMap() };
// чужие тексты (письма, имена, адреса, коды) не переводятся
const RAW = '.raw, #groupNames, .who, .subject, .code, .address, textarea, script, style';

function t(text) {
  const clean = text.trim();
  if (lang.code === 'ru' || !clean || !/[а-яё]/i.test(clean)) return text;
  let found = lang.exact[clean];
  if (found === undefined) {
    for (const [pattern, to] of lang.patterns) {
      const match = pattern.exec(clean);
      if (match) { let at = 0; found = to.replace(/\{\}/g, () => { const part = match[++at]; return lang.exact[part] ?? part; }); break; }
    }
  }
  return found === undefined ? text : text.replace(clean, () => found);
}

function translateNode(node) {
  if (node.nodeType === Node.TEXT_NODE) {
    if (lang.done.get(node) === node.data || !node.parentElement || node.parentElement.closest(RAW)) return;
    const next = t(node.data);
    lang.done.set(node, next);
    if (next !== node.data) node.data = next;
    return;
  }
  if (node.nodeType !== Node.ELEMENT_NODE) return;
  for (const name of ['placeholder', 'aria-label', 'title']) {
    const value = node.getAttribute(name);
    const next = value && t(value);
    if (value && next !== value) node.setAttribute(name, next);
  }
  if (node.tagName !== 'IFRAME') node.childNodes.forEach(translateNode);
}

async function setLanguage(code) {
  if (lang.code === code) return;
  const book = await (await fetch(`lang/${code}.json`)).json();
  const quote = (part) => part.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  lang.exact = book;
  lang.patterns = Object.entries(book).filter(([from]) => from.includes('{}'))
    .sort(([a], [b]) => b.length - a.length)
    .map(([from, to]) => [new RegExp(`^${from.split('{}').map(quote).join('([\\s\\S]*?)')}$`), to]);
  lang.code = code;
  document.documentElement.lang = code;
  document.title = t('Ловец кодов');
  translateNode(document.body);
  new MutationObserver((changes) => changes.forEach((change) => {
    if (change.type === 'childList') change.addedNodes.forEach(translateNode); else translateNode(change.target);
  })).observe(document.body, { subtree: true, childList: true, characterData: true, attributes: true, attributeFilter: ['placeholder', 'aria-label', 'title'] });
}
