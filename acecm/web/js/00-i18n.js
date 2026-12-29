// English is the source. Only the selected catalogue is served with the page.
const uiLanguages = {
  en: 'English', de: 'Deutsch', 'es-ES': 'Español (España)',
  'es-419': 'Español (Latinoamérica)', fr: 'Français', it: 'Italiano',
  ja: '日本語', ko: '한국어', pl: 'Polski', 'pt-BR': 'Português (Brasil)',
  ru: 'Русский', tr: 'Türkçe', 'zh-CN': '简体中文', 'zh-TW': '繁體中文（台灣）',
};
if (!uiCatalogs[document.documentElement.lang]) document.documentElement.lang = 'en';
const uiStrings = uiCatalogs[document.documentElement.lang] || {};

// Only format the catalogue template. A name can itself contain {0} or $&.
// As with the English UI, escape untrusted values at the HTML call site.
function uiText(english, ...values) {
  const text = Object.hasOwn(uiStrings, english) ? uiStrings[english] : english;
  return values.length ? text.replace(/\{(\d+)\}/g, (_, i) => String(values[i])) : text;
}

for (const [selector, attr] of [
  ['#brand', 'title'], ['#sections', 'aria-label'], ['#sections2', 'aria-label'],
  ['#themebtn', 'title'], ['#themebtn', 'aria-label'],
]) {
  const node = document.querySelector(selector);
  node.setAttribute(attr, uiText(node.getAttribute(attr)));
}
const dropHint = document.querySelector('#dropveil div');
dropHint.textContent = uiText(dropHint.textContent);

// A label used inside a sentence. Only English drops its capital: German nouns
// keep theirs, and lower-casing Turkish needs its own rules.
function uiInside(label) {
  return document.documentElement.lang === 'en' ? label.toLowerCase() : label;
}
