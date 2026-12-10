// 需要浏览器环境的组件测试配置（vitest + jsdom + @testing-library/react）：
// `tools/web-tests/hooks/` 是工作台 hook，`tools/web-tests/ui/` 是出错兜底、取值范围、确认框这类界面行为。
// `tools/web-tests/*.test.ts` 仍是纯函数测试，由 `node --test` 直接运行 TypeScript 源码，不在下面的匹配范围内。
import path from 'node:path';
import { defineConfig } from 'vitest/config';

export default defineConfig({
  resolve: {
    // 被测源码用 `@/` 别名导入（与 vite.config.ts 一致），在这里解析，测试不需要改动生产代码的导入路径
    alias: {
      '@': path.resolve(__dirname, './src'),
    },
  },
  test: {
    environment: 'jsdom',
    include: ['tools/web-tests/hooks/**/*.test.tsx', 'tools/web-tests/ui/**/*.test.tsx'],
    globals: false,
  },
});
