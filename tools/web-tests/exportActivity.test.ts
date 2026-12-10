import assert from 'node:assert/strict';
import { test } from 'node:test';

import { currentActivity, setActivity, setExporting } from '../../src/lib/workbenchActivity.ts';

// 整卷导出的会话在后端持有全局锁，弹窗被切走后没人收尾，所以导出进行中必须能被切页拦截看到
test('整卷导出进行中时活动状态为 exporting，且不会被同时进行的保存清掉', () => {
  try {
    assert.equal(currentActivity(), null);
    setExporting(true);
    assert.equal(currentActivity(), 'exporting');
    // 工作台里的保存开始、结束，不会把导出状态清掉
    setActivity('saving');
    assert.equal(currentActivity(), 'saving');
    setActivity(null);
    assert.equal(currentActivity(), 'exporting');
    // 同时开着两个导出弹窗（书架 / 工作台 / 阅读器各一个）时，要等全部结束
    setExporting(true);
    setExporting(false);
    assert.equal(currentActivity(), 'exporting');
    setExporting(false);
    assert.equal(currentActivity(), null);
  } finally {
    setActivity(null);
    setExporting(false);
    setExporting(false);
  }
});
