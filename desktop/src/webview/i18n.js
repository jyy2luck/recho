let translations = document.documentElement.lang === 'en-US' ? englishLabels : {};
// Only translate authored labels. Captures, input and persisted keys stay untouched.
function t(message, ...values) {
  if (typeof message === 'string') return Object.hasOwn(translations, message) ? translations[message] : message;
  const key = message.map((part, i) => (i ? '{' + (i - 1) + '}' : '') + part).join('');
  return t(key).replace(/\{(\d+)\}/g, (_, index) => values[index]);
}

const languageTables = [];
t.table = build => {
  const labels = build();
  languageTables.push(() => Object.assign(labels, build()));
  return labels;
};

// Keep the original keys on authored controls only, including hidden workbench tabs.
function bindAttribute(element, name, label) {
  element.setAttribute(name, typeof label === 'function' ? '' : label);
  if (typeof label === 'function') bindLabel(element, element.getAttributeNode(name), label);
}

function bindLabel(element, node, render) {
  node.nodeValue = render();
  element.toggleAttribute('data-i18n', true);
  (element.languageLabels ??= []).push({node, render, previous: node.nodeValue});
}

function bindMarkup(element, node) {
  const source = node.nodeValue;
  const key = source.trim();
  if (!Object.hasOwn(englishLabels, key)) return;
  bindLabel(element, node, () => source.replace(key, () => t(key)));
}

function translateMarkup(root) {
  for (const element of root.querySelectorAll('*')) {
    if (element.tagName === 'SCRIPT' || element.languageLabels) continue;
    if (element.hasAttribute('data-tab')) element.dataset.label = element.textContent;
    for (const attr of ['title', 'placeholder', 'aria-label', 'alt']) {
      const node = element.getAttributeNode(attr);
      if (node) bindMarkup(element, node);
    }
    for (const node of element.childNodes) {
      if (node.nodeType === Node.TEXT_NODE) bindMarkup(element, node);
    }
  }
  return root;
}

function changeLanguage(preference) {
  const locale = preference === 'system' ? systemLocale : preference;
  if (document.documentElement.lang === locale) return false;
  document.documentElement.lang = locale;
  translations = locale === 'en-US' ? englishLabels : {};
  for (const refresh of languageTables) refresh();
  for (const element of document.querySelectorAll('[data-i18n]')) {
    for (const label of element.languageLabels ?? []) {
      // A status renderer may have taken ownership since startup.
      if (label.node.nodeValue === label.previous) label.node.nodeValue = label.previous = label.render();
    }
  }
  return true;
}

if (document.body) translateMarkup(document.body);
