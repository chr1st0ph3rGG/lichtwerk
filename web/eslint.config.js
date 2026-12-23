import js from '@eslint/js';
import prettier from 'eslint-config-prettier';
import svelte from 'eslint-plugin-svelte';
import globals from 'globals';

export default [
  { ignores: ['dist/', 'coverage/', 'node_modules/'] },
  js.configs.recommended,
  ...svelte.configs['flat/recommended'],
  prettier,
  ...svelte.configs['flat/prettier'],
  {
    languageOptions: {
      ecmaVersion: 'latest',
      sourceType: 'module',
      globals: {
        ...globals.browser,
        $state: 'readonly',
        $derived: 'readonly',
        $props: 'readonly',
        $effect: 'readonly',
        $bindable: 'readonly',
        $inspect: 'readonly'
      }
    },
    rules: {
      // Local, non-reactive URL, URLSearchParams, Set, and Map instances are
      // intentional; reactive state replaces collections instead of mutating them.
      'svelte/prefer-svelte-reactivity': 'off'
    }
  },
  {
    files: ['tests/**/*.js', '*.config.js', 'eslint.config.js'],
    languageOptions: { globals: { ...globals.node } }
  }
];
