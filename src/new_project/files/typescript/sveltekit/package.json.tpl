{
  "name": "{{kebab}}",
  "version": "0.1.0",
  "private": true,
  "type": "module",
  "imports": {
    "#lib/*": "./src/lib/*"
  },
  "scripts": {
    "dev": "vite dev",
    "build": "vite build",
    "preview": "vite preview",
    "prepare": "svelte-kit sync",
    "check": "svelte-kit sync && svelte-check",
    "test": "vitest run"
  },
  "devDependencies": {
    "@sveltejs/adapter-auto": "10.0.0",
    "@sveltejs/kit": "3.7.0",
    "@sveltejs/vite-plugin-svelte": "7.4.0",
    "svelte": "5.63.0",
    "svelte-check": "4.8.2",
    "typescript": "6.0.3",
    "vite": "8.4.6",
    "vitest": "5.1.2"
  }
}
