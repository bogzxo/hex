{
  "$schema": "./node_modules/@angular/cli/lib/config/schema.json",
  "version": 1,
  "cli": { "analytics": false },
  "projects": {
    "{{kebab}}": {
      "projectType": "application",
      "root": "",
      "sourceRoot": "src",
      "architect": {
        "build": {
          "builder": "@angular/build:application",
          "options": {
            "browser": "src/main.ts",
            "tsConfig": "tsconfig.app.json",
            "styles": ["src/style.css"]
          },
          "configurations": {
            "development": { "optimization": false, "extractLicenses": false, "sourceMap": true }
          }
        },
        "serve": {
          "builder": "@angular/build:dev-server",
          "options": { "buildTarget": "{{kebab}}:build:development" }
        },
        "test": {
          "builder": "@angular/build:unit-test",
          "options": { "buildTarget": "{{kebab}}:build:development", "tsConfig": "tsconfig.spec.json" }
        }
      }
    }
  }
}
