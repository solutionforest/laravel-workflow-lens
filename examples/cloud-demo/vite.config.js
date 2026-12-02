import { defineConfig } from "vite";

export default defineConfig({
  publicDir: false,
  build: {
    outDir: "public/demo-assets",
    lib: {
      entry: "resources/flow.js",
      formats: ["es"],
      fileName: () => "flow.js",
    },
  },
});
