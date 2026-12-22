import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createTranslator, defaultLocale } from '@omuvo/ui/i18n';

test('workbench messages default to Simplified Chinese', () => {
  assert.equal(defaultLocale, 'zh-CN');
  assert.equal(createTranslator()('welcome.title'), '想从哪里开始？');
});

test('regional English locales resolve to the English catalog', () => {
  assert.equal(createTranslator('en-GB')('welcome.explain.label'), 'Explain code');
  assert.equal(
    createTranslator('EN-us')('welcome.explain.prompt'),
    'Please explain how this code works:\n',
  );
});

test('unknown locales and missing translations fall back to Simplified Chinese', () => {
  assert.equal(createTranslator('fr-FR')('welcome.title'), '想从哪里开始？');
  assert.equal(createTranslator('en')('session.new'), '新建会话');
});
