import { build } from 'vite';
await build({
  plugins: [
    {
      name: 'batch-test',
      transformIndexHtml: {
        order: 'pre',
        handler(html) {
          return html.replace('</body>', '<script type="module" src="/tests/desktop/auto-batch.mjs"></script></body>');
        },
      },
    },
  ],
  build: { outDir: process.argv[2], emptyOutDir: false },
});
