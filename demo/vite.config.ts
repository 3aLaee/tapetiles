import { fileURLToPath } from 'node:url'
import { defineConfig, loadEnv } from 'vite'
import { dataset } from './vite/dataset.ts'

const path = (relative: string): string => fileURLToPath(new URL(relative, import.meta.url))

/** The synthetic dataset used when VITE_DATA_URL is not set. Its moments live with the demo. */
const BUNDLED = '/data/synthetic/'

export default defineConfig(({ mode }) => {
  const configured = loadEnv(mode, path('.')).VITE_DATA_URL
  const folders = [path('datasets/synthetic'), path('../spec/fixtures/synthetic')]
  return {
    // Relative addresses let the built page live in any folder of a static host.
    base: './',
    plugins: configured ? [] : [dataset({ base: BUNDLED, folders })],
    define: {
      'import.meta.env.VITE_DATA_URL': JSON.stringify(configured ?? `.${BUNDLED}manifest.json`),
    },
    resolve: { alias: { tapetiles: path('../js/src/index.ts') } },
  }
})
