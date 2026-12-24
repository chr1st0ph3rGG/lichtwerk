import { defineConfig, mergeConfig } from 'vitest/config';
import { svelteTesting } from '@testing-library/svelte/vite';
import viteConfig from './vite.config.js';

export default mergeConfig(
  viteConfig,
  defineConfig({
    plugins: [svelteTesting()],
    test: {
      environment: 'jsdom',
      setupFiles: ['./tests/setup.js'],
      coverage: {
        provider: 'v8',
        include: ['src/**/*.{js,svelte}'],
        // The entry point only mounts the application root and has no standalone logic.
        exclude: ['src/main.js'],
        reporter: ['text', 'html', 'json-summary', 'lcov'],
        thresholds: {
          lines: 90
        }
      }
    }
  })
);
