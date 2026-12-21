'use strict';
const api = typeof browser === 'object' ? browser : chrome;
const firefox = typeof browser === 'object';
function invoke(name, ...args) {
  if (firefox) return api.storage.local[name](...args);
  return new Promise((resolve, reject) => api.storage.local[name](...args, value => {
    const error = chrome.runtime.lastError; if (error) reject(new Error(error.message)); else resolve(value);
  }));
}
const input = document.getElementById('connection');
const status = document.getElementById('status');
async function save(text) {
  const connection = JSON.parse(text);
  if (!Number.isInteger(connection.port) || connection.port < 1 || connection.port > 65535 ||
      !/^[0-9a-f]{32}$/.test(connection.token) || !['edge', 'chrome', 'firefox'].includes(connection.browser)) throw new Error('连接数据无效');
  await invoke('set', { connection, status: '正在连接此配置' });
  input.value = '';
  status.textContent = `已保存 ${connection.browser} · ${connection.label} 配置连接`;
}
document.getElementById('save').addEventListener('click', () => save(input.value).catch(error => status.textContent = error.message));
document.getElementById('disconnect').addEventListener('click', async () => { await invoke('remove', ['connection', 'lastRestore']); status.textContent = '已断开此配置'; });
if (location.hash.length > 1) {
  const connection = decodeURIComponent(location.hash.slice(1));
  history.replaceState(null, '', location.pathname);
  save(connection).catch(error => status.textContent = error.message);
}
setInterval(async () => {
  const value = await invoke('get', ['connection', 'status']);
  if (value.connection) status.textContent = `${value.connection.browser} · ${value.connection.label}\n${value.status || '等待连接'}`;
}, 1000);
