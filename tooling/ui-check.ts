import { globSync, readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { relative, resolve, sep } from 'node:path';
import { isDeepStrictEqual } from 'node:util';
import { parse } from 'postcss';

const literal =
  /#[\da-f]{3,4}(?:[\da-f]{3,4})?\b|\b(?:rgba?|hsla?|hwb|(?:ok)?l(?:ab|ch)|color|device-cmyk)\s*\(|\b(?:color|background(?:Color)?|fill|stroke|border(?:Color)?)\s*[:=]\s*['"]?(?:white|black|red|green|blue|purple|gr[ae]y|orange|pink|yellow|rebeccapurple)\b/i;
const palette =
  /\b(?:bg|text|border(?:-[trblxyse])?|divide|outline|ring(?:-offset)?|shadow|inset-shadow|inset-ring|drop-shadow|accent|caret|fill|stroke|decoration|placeholder|from|via|to)-(?:(?:black|white)\b|(?:slate|gr[ae]y|zinc|neutral|stone|red|orange|amber|yellow|lime|green|emerald|teal|cyan|sky|blue|indigo|violet|purple|fuchsia|pink|rose|taupe|mauve|mist|olive)-\d+)|--color-(?:[a-z]+-\d+|black|white)\b|\bvar\(\s*--(?:neutral|red|green|amber|indigo)-\d+/i;
const remote =
  /(?:https?:)?\/\/(?:fonts\.|use\.typekit\.|[^\s'")]+?\.(?:woff2?|ttf|otf|eot)\b)|(?:url\(\s*|@import\s+|<link\b[^>]*href\s*=\s*)['"]?(?:https?:)?\/\//i;

export function checkTokens(css: string, startupTheme?: unknown) {
  let backgroundColor: string | undefined;
  const keys = { dark: new Set<string>(), light: new Set<string>() };
  const errors: string[] = [];
  const root = parse(css);
  root.walkDecls((declaration) => {
    if (!declaration.prop.startsWith('--') && literal.test(declaration.toString()))
      errors.push('literal color outside token declaration');
  });
  root.walkRules((rule) => {
    for (const theme of ['dark', 'light'] as const) {
      const selector = new RegExp('\\[data-theme\\s*=\\s*["\\x27]?' + theme + '["\\x27]?\\]');
      if (!rule.selectors.some((item) => selector.test(item))) continue;
      for (const node of rule.nodes) {
        if (node.type !== 'decl' || !node.prop.startsWith('--')) continue;
        if (keys[theme].has(node.prop)) errors.push(theme + ' duplicates ' + node.prop);
        keys[theme].add(node.prop);
        if (theme === 'dark' && node.prop === '--neutral-1') backgroundColor = node.value;
      }
    }
  });
  for (const theme of ['dark', 'light'] as const) {
    if (!keys[theme].size) errors.push(theme + ' theme missing or empty');
    for (const key of keys[theme]) {
      if (!keys[theme === 'dark' ? 'light' : 'dark'].has(key))
        errors.push(key + ' is only defined in ' + theme);
    }
  }
  if (
    startupTheme !== undefined &&
    (!backgroundColor || !isDeepStrictEqual(startupTheme, { backgroundColor }))
  )
    errors.push('Desktop startup background must match the dark neutral-1 token');
  return errors;
}

export function checkSource(file: string, source: string, tokens = false, startupTheme?: unknown) {
  const errors: string[] = [];
  const report = (message: string) => errors.push(file + ': ' + message);
  const content = source.replace(/\/\*[\s\S]*?\*\//g, '');
  if (remote.test(content)) report('remote font or stylesheet');
  if (tokens) {
    for (const error of checkTokens(content, startupTheme)) report(error);
  } else {
    if (literal.test(content)) report('literal color');
    if (palette.test(content)) report('non-semantic palette');
  }

  if (/--(?:accent|accent-soft|accent-dark|line|surface|sidebar)\s*[:,)]/m.test(content))
    report('legacy CSS alias');

  const tag = file.endsWith('.html') ? /<select(?=[\s/>])/gi : /<select(?=[\s/>])/g;
  for (const match of content.matchAll(tag)) {
    report('new native select at line ' + content.slice(0, match.index).split('\n').length);
  }
  if (
    /\b(?:createElement|jsx|jsxs)\s*\(\s*['"]select['"]|\bcreateElementNS\s*\([^,]+,\s*['"]select['"]/.test(
      content,
    )
  )
    report('new native select');
  return errors;
}

function check() {
  const errors: string[] = [];
  let tokens: string | undefined;
  try {
    const fromWeb = createRequire(resolve('apps/web/package.json'));
    tokens = relative('.', fromWeb.resolve('@omuvo/ui/tokens.css')).split(sep).join('/');
  } catch {
    errors.push('Missing @omuvo/ui/tokens.css export');
  }
  const files = new Set(
    globSync('{apps/web,apps/desktop,packages/ui}/**/*.{css,html,svg,ts,tsx,js,jsx,mjs,cts,cjs}', {
      exclude: ['**/node_modules/**', '**/dist/**', '**/tests/**', '**/test/**'],
    }).map((path) => path.split(sep).join('/')),
  );
  if (tokens && !files.has(tokens)) errors.push('Token entry is outside the checked sources');
  const startupTheme: unknown = JSON.parse(readFileSync('apps/desktop/startup-theme.json', 'utf8'));
  for (const file of files) {
    errors.push(...checkSource(file, readFileSync(file, 'utf8'), file === tokens, startupTheme));
  }
  if (errors.length) {
    console.error(errors.join('\n'));
    process.exitCode = 1;
  } else {
    console.log('Checked ' + files.size + ' UI sources');
  }
}

if (import.meta.main) check();
