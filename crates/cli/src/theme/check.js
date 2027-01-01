// Run by `3pino-works theme check` in a running app, so that the app's own CSS engine reads the theme. The command
// declares `css`, the theme's text, before this.
const read = (sheet) => {
  const found = { set: [], used: [] };
  const walk = (rules) => {
    for (const rule of rules) {
      if (rule.style) {
        for (const name of rule.style) {
          if (name.startsWith('--')) found.set.push([name, rule.style.getPropertyValue(name).trim()]);
        }
        for (const [, name] of rule.style.cssText.matchAll(/var\(\s*(--[^\s,)]+)/g)) found.used.push(name);
      }
      if (rule.cssRules) walk(rule.cssRules);
    }
  };
  walk(sheet.cssRules);
  return found;
};

const sheet = new CSSStyleSheet();
sheet.replaceSync(css);
const theme = read(sheet);

// The apps adopt the themes (document.adoptedStyleSheets), so these are the app's own styles only
const defaults = new Map();
const used = new Set(theme.used);
for (const own of document.styleSheets) {
  let found;
  try {
    found = read(own);
  } catch {
    continue;
  }
  for (const [name, value] of found.set) defaults.set(name, [...(defaults.get(name) ?? []), value]);
  for (const name of found.used) used.add(name);
}
const first = [...defaults].map(([name, values]) => [name, values[0]]);

// A broken value shows only where it is used. Each is used as one of these properties on a child of `box`, which has
// a value of its own: when the value is broken, the child takes the box's.
const KINDS = { color: ['color', 'rgb(1, 2, 3)'], length: ['text-indent', '12345px'], number: ['line-height', '12345'] };
const box = document.createElement('div');
box.style.setProperty('display', 'none');
for (const [property, value] of Object.values(KINDS)) box.style.setProperty(property, value);
document.documentElement.append(box);
const fits = (kind, value, variables) => {
  const [property] = KINDS[kind];
  const child = document.createElement('div');
  for (const [name, variable] of variables) child.style.setProperty(name, variable);
  child.style.setProperty('--theme-check', value);
  child.style.setProperty(property, 'var(--theme-check)');
  box.append(child);
  const valid = getComputedStyle(child).getPropertyValue(property) !== getComputedStyle(box).getPropertyValue(property);
  child.remove();
  return valid;
};

// What the app itself puts into the variable tells what it has to be. A bare 0 would fit several, so it tells nothing
const kindOf = (name) => {
  for (const value of defaults.get(name) ?? []) {
    const kind = value !== '0' && Object.keys(KINDS).find((candidate) => fits(candidate, value, first));
    if (kind) return kind;
  }
};

const variables = [...new Map([...first, ...theme.set])];
const invalid = [];
for (const [name, value] of theme.set) {
  // Valid, but no different from the box's own value
  if (/currentcolor|^(inherit|initial|unset|revert|revert-layer)$/i.test(value)) continue;
  const kind = kindOf(name);
  if (kind && !fits(kind, value, variables)) invalid.push({ name, value: value.slice(0, 200), kind });
}
box.remove();

const names = [...new Set(theme.set.map(([name]) => name))];

// A missing bracket swallows the declarations after it without a word, so what the text declares is compared with
// what the browser read
const text = css.replace(/\/\*[\s\S]*?(\*\/|$)/g, '');
const declared = [...text.matchAll(/(?:^|[{;])\s*(--[^\s:;{}()]+)\s*:/g)].map(([, name]) => name);

return {
  variables: names.length,
  unread: [...new Set(declared)].filter((name) => !names.includes(name)),
  unknown: names.filter((name) => !defaults.has(name) && !used.has(name)),
  invalid,
};
