// Only translate authored labels. Captures, input and persisted keys stay untouched.
function t(message, ...values) {
  if (typeof message === 'string') return Object.hasOwn(translations, message) ? translations[message] : message;
  const key = message.map((part, i) => (i ? '{' + (i - 1) + '}' : '') + part).join('');
  return t(key).replace(/\{(\d+)\}/g, (_, index) => values[index]);
}

function translateMarkup(root) {
  for (const element of root.querySelectorAll('*')) {
    if (element.tagName === 'TEMPLATE') translateMarkup(element.content);
    if (element.tagName === 'SCRIPT') continue;
    for (const attr of ['title', 'placeholder', 'aria-label', 'alt']) {
      if (element.hasAttribute(attr)) element.setAttribute(attr, t(element.getAttribute(attr)));
    }
    for (const node of element.childNodes) {
      if (node.nodeType !== Node.TEXT_NODE) continue;
      const label = node.data.trim();
      if (Object.hasOwn(translations, label)) node.data = node.data.replace(label, () => t(label));
    }
  }
}

if (document.documentElement.lang === 'en-US') translateMarkup(document.body);
