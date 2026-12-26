function setUiLanguage(language) {
  document.documentElement.lang = ['zh-TW', 'en'].includes(language) ? language : 'zh-CN';
}

function uiText(simplified, traditional, english) {
  const language = document.documentElement.lang;
  return language === 'en' ? english : language === 'zh-TW' ? traditional : simplified;
}

function topSurface(state) {
  const mac = state?.desktopStyle === 'macos';
  return {
    mac,
    action: mac ? 'toggleMenuBar' : 'toggleActivityIsland',
    enabled: mac ? !!(state.menuBar?.enabled ?? state.menuBar?.running) : !!state?.activityIsland?.running,
    running: mac ? !!state.menuBar?.running : !!state?.activityIsland?.running,
    title: mac ? uiText('顶部状态栏', '頂部狀態列', 'Menu Bar') : uiText('灵动岛', '動態島', 'Island'),
  };
}

function dockReflectionVisible(state) {
  return state?.desktopStyle !== 'macos' && state?.dock?.reflection !== false;
}

function memoryLabels(metrics) {
  const used = metrics.memoryUsedGb;
  const total = metrics.memoryTotalGb;
  if (!Number.isFinite(used) || !Number.isFinite(total) || total <= 0 || used < 0 || used > total) {
    return { memUsed:'--', memTotal:'--', memFree:'--', ratio:'--' };
  }
  return { memUsed:used.toFixed(1), memTotal:total.toFixed(1), memFree:(total-used).toFixed(1),
    ratio:`${used.toFixed(1)} / ${total.toFixed(1)} GB` };
}

function coreLabel(metrics) {
  return metrics.cpuLogicalCores && Number.isFinite(metrics.cpuActiveCores)
    ? `${metrics.cpuActiveCores.toFixed(1)}/${metrics.cpuLogicalCores} ${uiText('核','核','cores')}` : '';
}
