import path from 'node:path';
import fs from 'node:fs';
import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';
import tailwindcss from '@tailwindcss/vite';

export default defineConfig({
  plugins: [react(), tailwindcss(), {
    name: 'offline-help',
    // 只在打开帮助时加载。脚本作为同源静态文件发布，保留 Tauri 的 CSP。
    configureServer(server) {
      server.middlewares.use((req, res, next) => {
        const file = req.url?.split('?')[0];
        if (file !== '/help.html' && file !== '/help.js') return next();
        res.setHeader('Content-Type', file.endsWith('.js') ? 'text/javascript; charset=utf-8' : 'text/html; charset=utf-8');
        res.end(helpAssets()[file.slice(1)]);
      });
    },
    generateBundle() {
      for (const [fileName, source] of Object.entries(helpAssets())) {
        this.emitFile({ type: 'asset', fileName, source });
      }
    },
  }],
  resolve: {
    alias: {
      '@': path.resolve(__dirname, './src'),
    },
  },
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    watch: {
      ignored: ['**/src-tauri/**'],
    },
  },
});

function helpAssets(): Record<string, string> {
  const html = fs.readFileSync(path.resolve(__dirname, 'docs/user-guide/index.html'), 'utf8');
  const script = html.match(/<script>([\s\S]*?)<\/script>/);
  if (!script) throw new Error('请重新生成 docs/user-guide/index.html');
  return {
    'help.html': html.replace(script[0], '<script src="/help.js"></script>'),
    'help.js': script[1],
  };
}
