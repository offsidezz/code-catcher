'use strict';
/* Оформление: значки, виды, фоны и цвета. */
const ICONS = {
  mail: 'M3 6h18v12H3zM3.500 6.500l8.500 6.500 8.500-6.500',
  codes: 'M10 4L8 20M16 4l-2 16M4.500 9h16M3.500 15h16',
  boxes: 'M4 13l2.500-8h11L20 13v6H4zM4 13h5a3 3 0 0 0 6 0h5',
  clean: 'M5 4h11v15H7a2 2 0 0 1-2-2zM16 9h3v8a2 2 0 0 1-2 2h-2M8 8h5M8 12h5',
  look: 'M12 3s6.500 6.600 6.500 11a6.500 6.500 0 0 1-13 0C5.500 9.600 12 3 12 3zM9 14.500a3 3 0 0 0 3 3',
  settings: 'M4 7h8M16 7h4M4 17h4M12 17h8M12 7a2 2 0 1 0 4 0 2 2 0 1 0-4 0M8 17a2 2 0 1 0 4 0 2 2 0 1 0-4 0',
  star: 'M12 4l2.500 5.100 5.600.8-4.100 3.900 1 5.600-5-2.600-5 2.600 1-5.600-4.100-3.900 5.600-.8z',
  important: 'M4 6h10l5 6-5 6H4l4-6z',
  sent: 'M4 11.500L20 4l-6 16-3-7zM11 13l9-9',
  drafts: 'M5 19l1-4L16 5l3 3L9 18zM14 7l3 3',
  all: 'M4 8h16v11H4zM6 5h12',
  archive: 'M4 5h16v4H4zM5 9v10h14V9M10 13h4',
  junk: 'M12 4.500L20.500 19h-17zM12 10v4M12 16.500v.2',
  trash: 'M5 7h14M9 7V4h6v3M7 7l1 13h8l1-13M10.500 11v5M13.500 11v5',
  page: 'M6 3h8l4 4v14H6zM14 3v4h4M9 12h6M9 16h4',
  folder: 'M3 6h6l2 2h10v11H3z',
  tag: 'M4 4h8l8 8-8 8-8-8zM8 8v.1',
  clock: 'M4 12a8 8 0 1 0 16 0 8 8 0 1 0-16 0M12 8v4l3 2',
  reply: 'M9 7l-5 5 5 5M4 12h9a7 7 0 0 1 7 6',
  replyall: 'M8 7l-5 5 5 5M13 7l-5 5 5 5M8 12h6a7 7 0 0 1 7 6',
  forward: 'M15 7l5 5-5 5M20 12h-9a7 7 0 0 0-7 6',
  reload: 'M20 12a8 8 0 1 1-2.300-5.600M20 4v4.500h-4.500',
  back: 'M14.500 6l-6 6 6 6',
  more: 'M6 12v.1M12 12v.1M18 12v.1',
  read: 'M3.500 10L12 4l8.500 6v9h-17zM3.500 10l8.500 6 8.500-6',
  moon: 'M19.500 14A7.500 7.500 0 1 1 10 4.500a6 6 0 0 0 9.500 9.500z',
  clip: 'M19 11l-7.500 7.500a4 4 0 0 1-5.700-5.700L13 5.600a2.700 2.700 0 0 1 3.800 3.800L9.600 16.600a1.300 1.300 0 0 1-1.900-1.900L14 8.500',
};

function icon(name) {
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  svg.setAttribute('viewBox', '0 0 24 24');
  svg.setAttribute('aria-hidden', 'true');
  svg.classList.add('ico');
  const path = document.createElementNS('http://www.w3.org/2000/svg', 'path');
  path.setAttribute('d', ICONS[name] || ICONS.folder);
  svg.append(path);
  return svg;
}
document.querySelectorAll('[data-icon]').forEach((node) => node.prepend(icon(node.dataset.icon)));

const FOLDER_ICONS = { inbox: 'boxes', flagged: 'star', category: 'tag', custom: 'folder' };
const folderIcon = (folder) => (folder.id === '@drafts' ? 'page' : folder.id === '@later' ? 'clock' : FOLDER_ICONS[folder.role] || folder.role);

const DESIGNS = [['glass', 'Стекло'], ['minimal', 'Минимал'], ['soft', 'Мягкий'], ['cards', 'Карточки'], ['sharp', 'Строгий'],
  ['neon', 'Неон'], ['paper', 'Газета'], ['terminal', 'Терминал']];
const BACKDROPS = [['auto', 'Как в виде'], ['none', 'Ровный'], ['glow', 'Сияние'], ['horizon', 'Горизонт'], ['waves', 'Круги'], ['grid', 'Сетка'], ['dots', 'Точки']];

// название, фон, панели, текст, акцент
const THEMES = [
  ['mono', 'Чёрно-белая', '#000000', '#0c0c0c', '#ffffff', '#ffffff'],
  ['graphite', 'Графит', '#16171a', '#1f2125', '#e8e9ec', '#c9ccd3'],
  ['silver', 'Серебро', '#0e0f11', '#181a1d', '#eceef1', '#aeb6c2'],
  ['steel', 'Сталь', '#10151a', '#1a2129', '#e2e9f0', '#7fa3c7'],
  ['nord', 'Север', '#2e3440', '#3b4252', '#eceff4', '#88c0d0'],
  ['ocean', 'Океан', '#07131f', '#0d2033', '#e3f1ff', '#3ea6ff'],
  ['abyss', 'Бездна', '#020611', '#08122a', '#dbe7ff', '#4c8dff'],
  ['tokyo', 'Токио', '#16161e', '#1f2335', '#d5dcff', '#7aa2f7'],
  ['night', 'Полночь', '#0b0b1a', '#15152b', '#e6e6ff', '#7c7cff'],
  ['dracula', 'Дракула', '#1e1f29', '#282a36', '#f8f8f2', '#bd93f9'],
  ['violet', 'Фиалка', '#120a1c', '#1f1230', '#f1e8ff', '#a66cff'],
  ['plum', 'Слива', '#140a12', '#22121f', '#fbe8f6', '#e05fbf'],
  ['cyber', 'Киберпанк', '#0d0221', '#190b38', '#f5e9ff', '#ff2a9d'],
  ['sunset', 'Закат', '#170d14', '#261521', '#ffe9ef', '#ff6f91'],
  ['cherry', 'Вишня', '#150608', '#240c10', '#ffe9ea', '#e5484d'],
  ['coral', 'Коралл', '#1a0f0d', '#2a1915', '#ffece7', '#ff7a59'],
  ['ember', 'Угли', '#120c0a', '#1f1512', '#fbeae2', '#ff5c2b'],
  ['amber', 'Янтарь', '#14100a', '#221b10', '#fff3db', '#ffb224'],
  ['gold', 'Золото', '#0f0d08', '#1b1810', '#f7efdb', '#d9b45b'],
  ['coffee', 'Кофе', '#17110e', '#251c17', '#f3e9e0', '#d0a077'],
  ['lime', 'Лайм', '#0c1006', '#161d0c', '#effbdc', '#a4e635'],
  ['matrix', 'Матрица', '#000000', '#04120a', '#c8ffd4', '#00e05a'],
  ['forest', 'Лес', '#08120d', '#102017', '#e3f5ea', '#3ecf8e'],
  ['emerald', 'Изумруд', '#04110f', '#0a1f1b', '#dcfaf1', '#10b98f'],
  ['teal', 'Бирюза', '#051314', '#0c2224', '#dff8f8', '#2dd4bf'],
  ['aurora', 'Аврора', '#0a1018', '#131c28', '#e4f4f5', '#5eead4'],
  ['paper', 'Бумага', '#ffffff', '#f4f4f4', '#111111', '#111111'],
  ['pearl', 'Жемчуг', '#f1f0ee', '#ffffff', '#1f1e1c', '#1f1e1c'],
  ['snow', 'Снег', '#f3f5f8', '#ffffff', '#15181d', '#1f5fe0'],
  ['mist', 'Туман', '#eef0f3', '#e1e5ea', '#1c222b', '#475569'],
  ['arctic', 'Арктика', '#eff7f9', '#dceef3', '#0f2a33', '#0b7285'],
  ['sky', 'Небо', '#f3f9ff', '#e4f1fd', '#0e2238', '#0b66c2'],
  ['lavender', 'Лаванда', '#f7f5ff', '#ece8fd', '#221b3a', '#6941c6'],
  ['sakura', 'Сакура', '#fff5f7', '#ffe8ee', '#3a1f28', '#c92a62'],
  ['peach', 'Персик', '#fff6f0', '#ffe7d9', '#3a2015', '#c2410c'],
  ['sand', 'Песок', '#f6f0e6', '#ece2d0', '#2e2517', '#8a5a22'],
  ['latte', 'Латте', '#f5efe9', '#eadfd4', '#2f241c', '#8b5e3c'],
  ['lemon', 'Лимон', '#fffdf0', '#fbf5d0', '#2b2708', '#806600'],
  ['olive', 'Олива', '#f6f7ee', '#e9ecd6', '#23280f', '#5a6b16'],
  ['mint', 'Мята', '#f1fbf7', '#e0f5ec', '#0f2b20', '#0a7d55'],
].map(([id, name, bg, surface, text, accent]) => ({ id, name, colors: { bg, surface, text, accent } }));

const isLight = (color) => { const [r, g, b] = [1, 3, 5].map((i) => parseInt(color.slice(i, i + 2), 16)); return r * 0.3 + g * 0.6 + b * 0.1 > 140; };

// цвета, вид и фон: этого хватает и экрану замка, где настроек ещё нет
function applyColors(look) {
  const root = document.documentElement;
  Object.entries(look.colors).forEach(([key, value]) => root.style.setProperty(`--${key}`, value));
  root.style.setProperty('--on-accent', isLight(look.colors.accent) ? '#000000' : '#ffffff');
  root.style.setProperty('--size', `${look.font_size}px`);
  root.dataset.design = look.design;
  root.dataset.backdrop = look.backdrop;
  root.style.colorScheme = isLight(look.colors.bg) ? 'light' : 'dark';  // списки и флажки в цвет темы
  root.classList.toggle('light', isLight(look.colors.bg));
}

/* ---------- раздел «Оформление» ---------- */
// маленькое окно: полоса слева, строки и кнопка
function preview(colors) {
  const box = el('span', 'mini');
  Object.entries(colors || {}).forEach(([key, value]) => box.style.setProperty(`--${key}`, value));
  const side = el('i', 'miniside');
  const body = el('i', 'minibody');
  side.append(el('b'), el('s'), el('s'));
  body.append(el('s'), el('s'), el('b'));
  box.append(side, body);
  return box;
}

function drawLook() {
  const { settings } = state;
  const picker = (place, rows, key, attribute) => $(place).replaceChildren(...rows.map(([id, name]) => {
    const node = button('', 'pick', () => save({ [key]: id }));
    const box = preview();
    box.dataset[attribute] = id;
    node.append(box, el('span', '', name));
    node.setAttribute('aria-pressed', String(settings[key] === id));
    return node;
  }));
  picker('designs', DESIGNS, 'design', 'design');
  picker('backdrops', BACKDROPS, 'backdrop', 'backdrop');
  const swatch = (theme) => {
    const wrap = el('div', 'swatch');
    const pick = button('', 'pick', () => save({ theme: theme.id, colors: theme.colors }));
    pick.append(preview(theme.colors), el('span', THEMES.includes(theme) ? '' : 'raw', theme.name));
    pick.setAttribute('aria-pressed', String(settings.theme === theme.id));
    wrap.append(pick);
    if (theme.custom) {
      const remove = button('×', 'remove', () => save({ custom_themes: settings.custom_themes.filter((t) => t.id !== theme.id) }));
      remove.setAttribute('aria-label', `Удалить тему ${theme.name}`);
      wrap.append(remove);
    }
    return wrap;
  };
  const own = [...addonThemes(), ...settings.custom_themes.map((theme) => ({ ...theme, custom: true }))];
  const groups = [['Мои темы', own], ['Тёмные', THEMES.filter((x) => !isLight(x.colors.bg))], ['Светлые', THEMES.filter((x) => isLight(x.colors.bg))]];
  $('themes').replaceChildren(...groups.filter(([, rows]) => rows.length).flatMap(([name, rows]) => {
    const list = el('div', 'swatches');
    list.append(...rows.map(swatch));
    return [el('h3', '', name), list];
  }));
  all('[data-color]').forEach((input) => { input.value = settings.colors[input.dataset.color]; });
}

/* ---------- настройки: разделы сбоку и поиск ---------- */
(function groupSettings() {
  const page = document.getElementById('settings');
  const [nav, body] = ['setnav', 'setbody'].map((name) => { const node = document.createElement('div'); node.className = name; return node; });
  const find = document.createElement('input');
  Object.assign(find, { type: 'search', id: 'setSearch', placeholder: 'Поиск по настройкам' });
  find.setAttribute('aria-label', 'Поиск по настройкам');
  nav.append(find);
  const groups = [];
  for (const node of [...page.children]) {
    if (node.tagName === 'H2') {
      const group = document.createElement('div');
      group.className = 'setgroup';
      const link = document.createElement('button');
      link.type = 'button';
      link.className = 'folder';
      link.textContent = node.textContent;
      link.addEventListener('click', () => { mark(link); group.scrollIntoView({ block: 'start' }); });
      groups.push({ group, link });
      body.append(group);
      nav.append(link);
    }
    groups[groups.length - 1].group.append(node);
  }
  page.append(nav, body);
  const mark = (link) => groups.forEach((g) => g.link.setAttribute('aria-current', String(g.link === link)));
  mark(groups[0].link);
  page.addEventListener('scroll', () => {
    const edge = page.getBoundingClientRect().top + 90;
    const seen = groups.filter((g) => !g.group.classList.contains('miss'));
    const bottom = page.scrollTop + page.clientHeight >= page.scrollHeight - 4;
    const now = seen.findLast((g) => g.group.getBoundingClientRect().top <= edge) || seen[0];
    if (now && !(bottom && seen.some((g) => g.link.getAttribute('aria-current') === 'true'))) mark(now.link);
  }, { passive: true });
  find.addEventListener('input', () => {
    const needle = find.value.trim().toLowerCase();
    groups.forEach(({ group, link }) => {
      const [title, ...rows] = group.children;
      const whole = title.textContent.toLowerCase().includes(needle);
      const hits = rows.filter((row) => { const hit = whole || row.textContent.toLowerCase().includes(needle); row.classList.toggle('miss', !hit); return hit; });
      const miss = !!needle && !whole && !hits.length;
      group.classList.toggle('miss', miss);
      link.classList.toggle('miss', miss);
    });
  });
}());
