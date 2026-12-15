import js from "@eslint/js";
import globals from "globals";
import reactHooks from "eslint-plugin-react-hooks";
import tseslint from "typescript-eslint";

export default tseslint.config(
  { ignores: ["dist", "src-tauri/target", "src-tauri/gen"] },
  js.configs.recommended,
  ...tseslint.configs.recommended,
  reactHooks.configs.flat.recommended,
  {
    files: ["src/**/*.{ts,tsx}"],
    languageOptions: { globals: globals.browser },
  },
  {
    files: ["*.config.{js,ts}"],
    languageOptions: { globals: globals.node },
  },
  {
    // Local validation tooling (Node, not shipped): empty catch blocks are intentional retries.
    files: ["scripts/**/*.mjs"],
    languageOptions: { globals: { ...globals.node, WebSocket: "readonly" } },
    rules: { "no-empty": ["error", { allowEmptyCatch: true }] },
  },
);