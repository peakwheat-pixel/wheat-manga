import { isLoopbackUrl } from './providerDraft';

export const groups = ['本机服务', '云端直连', '聚合网关', '自定义兼容接口'] as const;
type Group = typeof groups[number];

function preset(group: Group, id: string, name: string, base_url: string, model: string) {
  const local = group === '本机服务';
  return { group, id, name, base_url, model, vlm_enabled: local, disable_thinking: local };
}

export const PROVIDER_PRESETS = [
  preset('本机服务','basalt-plan3-gemma4-26b','Basalt · Gemma4（日漫推荐）','http://127.0.0.1:8080/v1','gemma4-26b-abliterated'),
  preset('本机服务','basalt-plan1b-qwen4-heretic','Basalt · Heretic（韩/英漫推荐）','http://127.0.0.1:8080/v1','qwen4-heretic-gptq'),
  preset('本机服务','ollama-local','Ollama 本地','http://127.0.0.1:11434/v1','qwen3.5:9b'),
  preset('本机服务','lm-studio','LM Studio','http://127.0.0.1:1234/v1',''),
  preset('本机服务','llama-server','llama-server','http://127.0.0.1:8080/v1',''),
  preset('云端直连','openai','OpenAI GPT','https://api.openai.com/v1','gpt-4.1-mini'),
  preset('云端直连','gemini-openai','Google Gemini','https://generativelanguage.googleapis.com/v1beta/openai','gemini-4-hydrogen'),
  preset('云端直连','deepseek','DeepSeek','https://api.deepseek.com','deepseek-flash'),
  preset('云端直连','zhipu','智谱 GLM','https://open.bigmodel.cn/api/paas/v4','glm-4.7'),
  preset('云端直连','qwen','阿里云百炼 · 通义千问','https://dashscope.aliyuncs.com/compatible-mode/v1','qwen-plus'),
  preset('聚合网关','opencode','OpenCode','https://opencode.ai/inference/openai/v1','deepseek-v4.1-flash'),
  preset('聚合网关','command-code','Command Code','https://api.commandcode.ai/provider/v1','deepseek/deepseek-v4-flash'),
  preset('聚合网关','siliconflow','硅基流动 SiliconFlow','https://api.siliconflow.cn/v1','Qwen/Qwen2.5-72B-Instruct'),
  preset('自定义兼容接口','custom','自定义接口','',''),
];

export function providerGroup(url: string): Group {
  if (isLoopbackUrl(url)) return '本机服务';
  try {
    const origin = new URL(url).origin;
    return PROVIDER_PRESETS.find(p => p.base_url && new URL(p.base_url).origin === origin)?.group ?? '自定义兼容接口';
  } catch { return '自定义兼容接口'; }
}
