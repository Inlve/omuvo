export const defaultLocale = 'zh-CN';

const chinese = {
  'session.new': '新建会话',
  'status.runtimeUnavailable': '运行层不可用',
  'status.sessionUnavailable': '会话不可用',
  'status.reconnecting': '正在重连',
  'status.connecting': '正在连接',
  'status.connected': '运行层已连接',
  'welcome.label': '开始会话',
  'welcome.title': '想从哪里开始？',
  'welcome.description': '问一个问题，或者把手头的任务交给 Codex。',
  'welcome.explain.label': '解释代码',
  'welcome.explain.prompt': '请帮我解释这段代码的工作原理：\n',
  'welcome.plan.label': '制定计划',
  'welcome.plan.prompt': '请为以下任务整理一份可执行的计划：\n',
  'welcome.debug.label': '排查问题',
  'welcome.debug.prompt': '请帮我排查这个问题：\n',
};

export type MessageKey = keyof typeof chinese;

const english: Partial<Record<MessageKey, string>> = {
  'status.runtimeUnavailable': 'Runtime unavailable',
  'status.sessionUnavailable': 'Session unavailable',
  'status.reconnecting': 'Reconnecting',
  'status.connecting': 'Connecting',
  'status.connected': 'Runtime connected',
  'welcome.label': 'Start a session',
  'welcome.title': 'Where would you like to start?',
  'welcome.description': 'Ask a question or give Codex a task.',
  'welcome.explain.label': 'Explain code',
  'welcome.explain.prompt': 'Please explain how this code works:\n',
  'welcome.plan.label': 'Make a plan',
  'welcome.plan.prompt': 'Please create an actionable plan for this task:\n',
  'welcome.debug.label': 'Debug an issue',
  'welcome.debug.prompt': 'Please help me debug this issue:\n',
};

export function createTranslator(locale = defaultLocale) {
  const language = locale.toLowerCase().split('-')[0];
  const messages = language === 'en' ? english : chinese;
  return (key: MessageKey) => messages[key] ?? chinese[key];
}
