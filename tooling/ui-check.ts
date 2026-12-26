import { createHash } from 'node:crypto';
import { globSync, readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { relative, resolve, sep } from 'node:path';
import { parse } from 'postcss';

const legacyAliases = new Map([
  ['apps/web/src/workbench.css', 42],
  ['apps/web/src/conversation.css', 16],
  ['apps/web/src/sidebar.css', 16],
  ['apps/web/src/dialogs.css', 8],
]);

const legacySelects = new Map([
  ['apps/web/src/AgentControls.tsx', ['f6888a8d35f6e00f', '7d07a63f5271396a']],
  ['apps/web/src/ChangesPanel.tsx', ['f6bab68939f83d63']],
  ['apps/web/src/Composer.tsx', ['26d3b234616ca4f3']],
  ['apps/web/src/OrganizationDialog.tsx', ['39f676075f974d92', 'faf62c3a932f3a17']],
  ['apps/web/src/Sidebar.tsx', ['5cdebb6cb1ae6575']],
  ['apps/web/src/Workbench.tsx', ['7aef4233dac5c771', '6dfe416f4772289f']],
]);

const literal =
  /#[\da-f]{3,4}(?:[\da-f]{3,4})?\b|\b(?:rgba?|hsla?|hwb|(?:ok)?l(?:ab|ch)|color|device-cmyk)\s*\(|\b(?:color|background(?:Color)?|fill|stroke|border(?:Color)?)\s*[:=]\s*['"]?(?:white|black|red|green|blue|purple|gr[ae]y|orange|pink|yellow|rebeccapurple)\b/i;
const palette =
  /\b(?:bg|text|border(?:-[trblxyse])?|divide|outline|ring(?:-offset)?|shadow|inset-shadow|inset-ring|drop-shadow|accent|caret|fill|stroke|decoration|placeholder|from|via|to)-(?:(?:black|white)\b|(?:slate|gr[ae]y|zinc|neutral|stone|red|orange|amber|yellow|lime|green|emerald|teal|cyan|sky|blue|indigo|violet|purple|fuchsia|pink|rose|taupe|mauve|mist|olive)-\d+)|--color-(?:[a-z]+-\d+|black|white)\b|\bvar\(\s*--(?:neutral|red|green|amber|indigo)-\d+/i;
const remote =
  /(?:https?:)?\/\/(?:fonts\.|use\.typekit\.|[^\s'")]+?\.(?:woff2?|ttf|otf|eot)\b)|(?:url\(\s*|@import\s+|<link\b[^>]*href\s*=\s*)['"]?(?:https?:)?\/\//i;

export function checkTokens(css: string) {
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
  return errors;
}

export function checkSource(file: string, source: string, tokens = false) {
  const errors: string[] = [];
  const report = (message: string) => errors.push(file + ': ' + message);
  const content = source.replace(/\/\*[\s\S]*?\*\//g, '');
  if (remote.test(content)) report('remote font or stylesheet');
  if (tokens) {
    for (const error of checkTokens(content)) report(error);
  } else {
    const checked =
      file === 'apps/desktop/main.ts'
        ? content.replace("backgroundColor: '#09090b',", '')
        : content;
    if (literal.test(checked)) report('literal color');
    if (palette.test(checked)) report('non-semantic palette');
  }

  const aliases = content.match(
    /var\(\s*--(?:accent|accent-soft|accent-dark|line|surface|sidebar)\s*\)/g,
  );
  const limit = legacyAliases.get(file) ?? 0;
  if ((aliases?.length ?? 0) > limit) report('new legacy CSS alias');
  if ((aliases?.length ?? 0) < limit) report('reduce the legacy CSS baseline');

  const remaining = new Set(legacySelects.get(file));
  const tag = file.endsWith('.html') ? /<select(?=[\s/>])/gi : /<select(?=[\s/>])/g;
  for (const match of content.matchAll(tag)) {
    const end = content.indexOf('</select>', match.index);
    const element = content.slice(match.index, end + '</select>'.length);
    const id = createHash('sha256').update(element.replace(/\s+/g, ' ')).digest('hex').slice(0, 16);
    if (!remaining.delete(id))
      report('new native select at line ' + content.slice(0, match.index).split('\n').length);
  }
  if (
    /\b(?:createElement|jsx|jsxs)\s*\(\s*['"]select['"]|\bcreateElementNS\s*\([^,]+,\s*['"]select['"]/.test(
      content,
    )
  )
    report('new native select');
  if (remaining.size) report('reduce the native select baseline');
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
  for (const file of files) {
    errors.push(...checkSource(file, readFileSync(file, 'utf8'), file === tokens));
  }
  for (const file of [...legacyAliases.keys(), ...legacySelects.keys()]) {
    if (!files.has(file)) errors.push(file + ': delete obsolete UI baseline');
  }
  if (errors.length) {
    console.error(errors.join('\n'));
    process.exitCode = 1;
  } else {
    console.log('Checked ' + files.size + ' UI sources');
  }
}

if (import.meta.main) check();
