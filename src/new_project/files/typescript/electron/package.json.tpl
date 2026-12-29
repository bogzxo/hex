{
  "name": "{{kebab}}",
  "version": "0.1.0",
  "private": true,
  "main": "dist/main.js",
  "scripts": {
    "dev": "tsc && electron .",
    "build": "tsc",
    "test": "node --test"
  },
  "devDependencies": {
    "@types/node": "26.6.12",
    "electron": "45.8.2",
    "typescript": "6.0.3"
  }
}
