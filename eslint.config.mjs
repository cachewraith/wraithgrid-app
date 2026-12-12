import js from '@eslint/js'
import reactHooks from 'eslint-plugin-react-hooks'
import globals from 'globals'
import tseslint from 'typescript-eslint'

export default tseslint.config(
  {
    ignores: [
      'out/**',
      'dist/**',
      'node_modules/**',
      'docs/**',
      'test-results/**',
      'playwright-report/**',
      // Cargo build output (whisper.cpp's CMake writes .ts dependency files there).
      'desktop-rs/target/**',
      'host-rs/target/**',
      'app-rs/target/**',
      // Generated from annotate-page.ts (scripts/gen-annotate-picker.ts) for the GPUI preview.
      'app-rs/crates/app/assets/annotate-picker.js'
    ]
  },
  js.configs.recommended,
  ...tseslint.configs.recommended,
  {
    files: [
      'src/main/**/*.ts',
      'src/preload/**/*.ts',
      'tests/**/*.ts',
      '*.config.ts',
      '*.config.mjs'
    ],
    languageOptions: { globals: globals.node }
  },
  {
    // Tauri's preview frame loader (#171): runs in the preview's page.
    files: ['desktop-rs/src/**/*.js'],
    languageOptions: { globals: { ...globals.browser, __WG_APP_ORIGINS__: 'readonly' } }
  },
  {
    files: ['src/renderer/**/*.{ts,tsx}'],
    languageOptions: { globals: globals.browser },
    plugins: { 'react-hooks': reactHooks },
    rules: reactHooks.configs.flat['recommended-latest'].rules
  },
  {
    rules: {
      '@typescript-eslint/no-unused-vars': [
        'error',
        { argsIgnorePattern: '^_', varsIgnorePattern: '^_' }
      ],
      '@typescript-eslint/consistent-type-imports': 'error'
    }
  }
)
