/// <reference types="vite/client" />

interface ImportMetaEnv {
  /** Address of the manifest to open when the page is not given one. Set in vite.config.ts. */
  readonly VITE_DATA_URL: string
}
