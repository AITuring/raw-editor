import { build } from 'vite';
await build({
  plugins: [
    {
      name: 'batch-test',
      enforce: 'pre',
      transform(code, id) {
        // Keep the production export panel, settings, event listeners and IPC.
        // Only replace the OS directory picker in this isolated test bundle.
        if (!id.endsWith('/src/components/panel/right/ExportPanel.tsx')) return;
        const call = 'await open({';
        if (code.split(call).length !== 2) throw new Error('Unexpected export picker');
        return code.replace(call, 'await window.__chooseTestFolder({');
      },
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
