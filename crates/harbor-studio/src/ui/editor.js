  let smoothDraft = null;
  let smoothSaving = false;

  const smoothModuleNames = {
    'builtin.launcher': ['启动台','啟動台','Launcher'],
    'builtin.search': ['搜索','搜尋','Search'],
    'builtin.overview': ['窗口总览','視窗總覽','Window overview'],
    'builtin.apps': ['固定与运行中的应用','固定與執行中的應用程式','Pinned and running apps'],
    'builtin.tray': ['系统托盘','系統匣','System tray'],
    'builtin.activity': ['活动胶囊与时钟','活動膠囊與時鐘','Activity pill and clock'],
    'builtin.controls': ['控制中心','控制中心','Control Center'],
    'builtin.clock': ['时钟','時鐘','Clock'],
    'builtin.weather': ['天气','天氣','Weather'],
    'builtin.resources': ['资源指标','資源指標','Resources'],
    'builtin.wallpaper': ['壁纸','桌布','Wallpaper'],
    'builtin.desktops': ['虚拟桌面','虛擬桌面','Virtual desktops'],
  };
  const smoothSections = ['tools','apps','status'];
  const smoothSectionNames = {
    tools:['工具','工具','Tools'], apps:['应用','應用程式','Apps'], status:['状态','狀態','Status'],
  };
  const smoothDefaultSections = ['tools','tools','tools','apps','status','status','status'];
  const smoothHistory = [];
  const smoothWidthEdits = new Map();
  let smoothHistoryRevision = null;
  let smoothComposing = false;
  let smoothCompositionUntil = 0;
  let smoothGesture = null;
  let smoothClickUntil = 0;

  function smoothDefaultItems() {
    return Object.keys(smoothModuleNames).slice(0,7).map((module,index) => ({
      module, section:smoothDefaultSections[index], width:0, compact:false,
    }));
  }

  function smoothRead(value) {
    if (!value || typeof value.revision !== 'string' || !Array.isArray(value.order)
      || value.order.length !== 3 || new Set(value.order).size !== 3
      || !value.order.every(section => smoothSections.includes(section))) return null;
    const source = value.items === undefined ? smoothDefaultItems() : value.items;
    if (!Array.isArray(source)) return null;
    const modules = new Set();
    const items = [];
    for (const item of source) {
      if (!item || typeof item.module !== 'string' || !/^[^\s\u0000-\u001f\u007f]+$/u.test(item.module)
        || modules.has(item.module) || !smoothSections.includes(item.section)
        || !Number.isInteger(item.width) || (item.width !== 0 && (item.width < 32 || item.width > 240))
        || typeof item.compact !== 'boolean') return null;
      modules.add(item.module);
      items.push({module:item.module,section:item.section,width:item.width,compact:item.compact});
    }
    const hidden = value.hidden === undefined ? [] : value.hidden;
    if (!Array.isArray(hidden) || new Set(hidden).size !== hidden.length
      || !hidden.every(module => modules.has(module))) return null;
    return {revision:value.revision,order:[...value.order],hidden:[...hidden],items};
  }

  function smoothEqual(first, second) {
    return !!first && !!second && first.revision === second.revision
      && first.order.every((section,index) => section === second.order[index])
      && first.hidden.length === second.hidden.length && first.hidden.every(module => second.hidden.includes(module))
      && smoothSections.every(section => JSON.stringify(first.items.filter(item => item.section === section))
        === JSON.stringify(second.items.filter(item => item.section === section)));
  }

  function smoothState() {
    const layout = S?.dock?.smoothLayout;
    const saved = smoothRead(layout);
    const current = smoothRead(smoothDraft || layout);
    const conflict = !!smoothDraft && smoothDraft.revision !== layout?.revision;
    return {layout,saved,current,conflict,editable:!!saved && !!current && layout.writable === true
      && !layout.recovered && !conflict && !smoothSaving};
  }

  function smoothInputBlocked(event) {
    return smoothComposing || Date.now() < smoothCompositionUntil || event?.isComposing
      || event?.keyCode === 229 || document.hidden || document.hasFocus?.() === false;
  }

  function smoothActivityVisible() {
    const layout = smoothRead(S?.dock?.smoothLayout);
    return S?.desktopStyle === 'smooth' && !!S?.dock?.visible && !!layout
      && layout.items.some(item => item.module === 'builtin.activity') && !layout.hidden.includes('builtin.activity');
  }

  function setSmoothDraft(order, hidden, items) {
    const state = smoothState();
    if (!state.editable || smoothInputBlocked()) return false;
    const next = smoothRead({revision:state.layout.revision,order,hidden,items:items ?? state.current.items});
    if (!next || smoothEqual(next,state.current)) return false;
    if (smoothHistoryRevision !== state.layout.revision) {
      smoothHistory.length = 0;
      smoothHistoryRevision = state.layout.revision;
    }
    if (smoothHistory.length >= 128) smoothHistory.shift();
    smoothHistory.push(state.current);
    smoothDraft = smoothEqual(next,state.saved) ? null : next;
    smoothWidthEdits.clear();
    return true;
  }

  function smoothPatch(mutator) {
    const state = smoothState();
    if (!state.editable || smoothInputBlocked()) return false;
    const next = smoothRead(state.current);
    if (mutator(next) === false) return false;
    return setSmoothDraft(next.order,next.hidden,next.items);
  }

  function smoothOnPage() {
    return activeDetail === 'dock' && activeDetailSub === 4;
  }

  function smoothRefresh(selector) {
    if (!smoothOnPage()) return;
    renderDetail();
    if (selector && !document.hidden && document.hasFocus?.() !== false) {
      let target = document.querySelector(selector);
      if (!target || target.disabled) target = document.querySelector('[data-smooth-action="default"]');
      if (target && !target.disabled) {
        target.focus({preventScroll:true});
        target.scrollIntoView?.({block:'nearest', inline:'nearest', behavior:'instant'});
      }
    }
  }

  function smoothItemSelector(moduleId, suffix = '') {
    return `[data-smooth-item="${CSS.escape(moduleId)}"]${suffix}`;
  }

  function toggleSmoothModule(moduleId) {
    if (!smoothPatch(next => {
      if (!next.items.some(item => item.module === moduleId)) return false;
      const index = next.hidden.indexOf(moduleId);
      if (index < 0) next.hidden.push(moduleId);
      else next.hidden.splice(index,1);
    })) return false;
    smoothRefresh(`[data-smooth-module="${CSS.escape(moduleId)}"]`);
    return true;
  }

  function addSmoothModule(moduleId, section) {
    if (!Object.hasOwn(smoothModuleNames,moduleId) || !smoothSections.includes(section)) return false;
    if (!smoothPatch(next => {
      if (next.items.some(item => item.module === moduleId)) return false;
      next.items.push({module:moduleId,section,width:0,compact:false});
    })) return false;
    smoothRefresh(smoothItemSelector(moduleId,' [data-smooth-drag="item"]'));
    return true;
  }

  function removeSmoothModule(moduleId) {
    let section;
    if (!smoothPatch(next => {
      const item = next.items.find(entry => entry.module === moduleId);
      if (!item) return false;
      section = item.section;
      next.items = next.items.filter(entry => entry.module !== moduleId);
      next.hidden = next.hidden.filter(module => module !== moduleId);
    })) return false;
    smoothRefresh(`[data-smooth-add-select="${section}"]`);
    return true;
  }

  function moveSmoothModule(moduleId, section, index) {
    if (!smoothSections.includes(section) || !Number.isInteger(index) || index < 0) return false;
    if (!smoothPatch(next => {
      const moving = next.items.find(item => item.module === moduleId);
      if (!moving) return false;
      const remaining = next.items.filter(item => item.module !== moduleId);
      const group = remaining.filter(item => item.section === section);
      if (index > group.length) return false;
      const before = group[index];
      const insertion = before ? remaining.indexOf(before)
        : group.length ? remaining.indexOf(group[group.length-1]) + 1 : remaining.length;
      remaining.splice(insertion,0,{...moving,section});
      next.items = remaining;
    })) return false;
    smoothRefresh(smoothItemSelector(moduleId,' [data-smooth-drag="item"]'));
    return true;
  }

  function smoothMoveSectionTo(section, index) {
    if (!smoothSections.includes(section) || !Number.isInteger(index) || index < 0 || index > 2) return false;
    if (!smoothPatch(next => {
      const previous = next.order.indexOf(section);
      next.order.splice(previous,1);
      next.order.splice(index,0,section);
    })) return false;
    smoothRefresh(`[data-smooth-section="${section}"] [data-smooth-drag="section"]`);
    return true;
  }

  function moveSmoothSection(card, offset) {
    if (!card?.isConnected || !card.hasAttribute('data-movable') || !Number.isInteger(offset) || !offset) return false;
    const current = smoothState().current;
    return !!current && smoothMoveSectionTo(card.dataset.smoothSection,current.order.indexOf(card.dataset.smoothSection)+offset);
  }

  function updateSmoothModule(moduleId, field, value) {
    if (!['width','compact'].includes(field)) return false;
    return smoothPatch(next => {
      const item = next.items.find(entry => entry.module === moduleId);
      if (!item) return false;
      item[field] = value;
    });
  }

  function undoSmoothLayout() {
    const state = smoothState();
    if (!state.editable || smoothInputBlocked() || smoothHistoryRevision !== state.layout.revision || !smoothHistory.length) return false;
    const previous = smoothHistory.pop();
    smoothDraft = smoothEqual(previous,state.saved) ? null : smoothRead(previous);
    smoothWidthEdits.clear();
    smoothRefresh('[data-smooth-action="cancel"]');
    return true;
  }

  function smoothWidthValue(text) {
    if (typeof text !== 'string' || !/^\d+$/.test(text)) return null;
    const width = Number(text);
    return Number.isInteger(width) && (width === 0 || (width >= 32 && width <= 240)) ? width : null;
  }

  function smoothWidthInput(input) {
    if (!input?.isConnected || !smoothOnPage() || document.hidden || document.hasFocus?.() === false) return;
    const row = input.closest('[data-smooth-item]');
    const state = smoothState();
    const item = state.current?.items.find(entry => entry.module === row?.dataset.smoothItem);
    if (!state.editable || !item) return;
    const value = smoothWidthValue(input.value);
    if (value === item.width) smoothWidthEdits.delete(item.module);
    else smoothWidthEdits.set(item.module,{text:input.value,revision:state.layout.revision});
    input.setAttribute('aria-invalid',String(value === null));
    const pending = smoothWidthEdits.size > 0;
    const status = document.querySelector('[data-smooth-status]');
    if (status) status.textContent = smoothStatus(state);
    const root = input.closest('[data-smooth-editor]');
    for (const action of ['save','undo','cancel']) {
      const control = root?.querySelector(`[data-smooth-action="${action}"]`);
      if (control) control.disabled = action === 'save' ? pending || !smoothDraft || !state.editable
        : action === 'undo' ? pending || !state.editable || !smoothHistory.length
        : smoothSaving || (!smoothDraft && !pending && !smoothHistory.length);
    }
  }

  function commitSmoothWidth(input) {
    if (smoothInputBlocked() || input?.isConnected === false) return false;
    const moduleId = input?.closest('[data-smooth-item]')?.dataset.smoothItem;
    const state = smoothState();
    if (!moduleId || !state.editable) return false;
    const pending = smoothWidthEdits.get(moduleId);
    const width = smoothWidthValue(input.value);
    if (width === null) {
      input.setAttribute('aria-invalid','true');
      toast(uiText('宽度须为 0（自动）或 32–240 DIP 的整数。','寬度須為 0（自動）或 32–240 DIP 的整數。','Width must be 0 (auto) or an integer from 32 to 240 DIP.'));
      return false;
    }
    if (pending && pending.revision !== state.layout.revision) return false;
    const buffered = new Map(smoothWidthEdits);
    buffered.delete(moduleId);
    const changed = updateSmoothModule(moduleId,'width',width);
    smoothWidthEdits.clear();
    for (const [module,edit] of buffered) smoothWidthEdits.set(module,edit);
    smoothRefresh(smoothItemSelector(moduleId,' [data-smooth-width]'));
    return changed;
  }

  function smoothStatus(state) {
    if (state.conflict) return uiText('布局已在别处更改。取消草稿可载入最新布局。','佈局已在別處變更。取消草稿可載入最新佈局。','Layout changed elsewhere. Cancel to load the latest layout.');
    if (!state.saved || !state.current) return uiText('布局数据无效，请修复后重新载入。','佈局資料無效，請修復後重新載入。','Invalid layout data. Repair and reload it.');
    if (state.layout.recovered) return uiText('正在使用备份。请先修复布局文件。','正在使用備份。請先修復佈局檔案。','Using the backup. Repair the layout file to edit.');
    if (!state.layout.writable) return uiText('布局只读，请检查文件版本和权限。','佈局唯讀，請檢查檔案版本和權限。','Read-only layout. Check the file version and permissions.');
    if (smoothSaving) return uiText('保存中…','儲存中…','Saving…');
    if (smoothWidthEdits.size) return uiText('宽度输入尚未确认：按 Enter 或点击应用；Esc 放弃输入。','寬度輸入尚未確認：按 Enter 或點選套用；Esc 放棄輸入。','Unconfirmed width: press Enter or Apply; Escape discards the input.');
    if (smoothDraft) return uiText('尚未保存','尚未儲存','Unsaved changes');
    return S?.desktopStyle === 'smooth' ? uiText('当前布局','目前佈局','Current layout')
      : uiText('切换到 Smooth 后生效','切換至 Smooth 後生效','Applies when you switch to Smooth');
  }

  function smoothButton(label, attributes, enabled = true) {
    return `<button type="button" class="action-pill" ${attributes} ${enabled ? '' : 'disabled'}>${esc(label)}</button>`;
  }

  function smoothEditorHtml(layout, title) {
    const saved = smoothRead(layout);
    const current = smoothRead(smoothDraft || layout);
    const conflict = !!smoothDraft && smoothDraft.revision !== layout?.revision;
    const editable = !!saved && !!current && layout.writable === true && !layout.recovered && !conflict && !smoothSaving;
    const state = {layout,saved,current,conflict,editable};
    const shown = current || {order:smoothSections,hidden:[],items:[]};
    const positions = ['left','right'].includes(S?.dock?.edge)
      ? [uiText('上','上','Top'),uiText('中','中','Middle'),uiText('下','下','Bottom')]
      : [uiText('左','左','Left'),uiText('中','中','Middle'),uiText('右','右','Right')];
    const available = Object.keys(smoothModuleNames).filter(module => !shown.items.some(item => item.module === module));
    const pending = smoothWidthEdits.size > 0;
    const canUndo = editable && !pending && smoothHistoryRevision === layout.revision && smoothHistory.length > 0;
    const hasEdits = !!smoothDraft || pending || smoothHistory.length > 0;
    return `<h3 class="settings-page-title">${esc(title)}</h3>
      <section class="setting-group surface-editor smooth-editor s3-editor" data-smooth-editor>
        <style>
          .settings-body:has(.s3-editor){padding-bottom:0;scroll-padding-bottom:80px}
          .s3-editor .s3-groups{display:grid;gap:12px;padding:12px 0}
          .s3-editor .s3-group{min-width:0;border:1px solid var(--border);border-radius:14px;padding:10px}
          .s3-editor .s3-head,.s3-editor .s3-controls,.s3-editor .s3-add{display:flex;align-items:center;gap:8px;flex-wrap:wrap}
          .s3-editor .s3-head{margin-bottom:8px}.s3-editor .s3-head strong{flex:1;min-width:0}
          .s3-editor .s3-item{border:1px solid var(--border);border-radius:10px;padding:10px;margin:6px 0;overflow-wrap:anywhere}
          .s3-editor .s3-item[data-hidden]{opacity:.7}.s3-editor .s3-controls{margin-top:8px}
          .s3-editor [data-smooth-drag]{cursor:grab;touch-action:none;user-select:none;scroll-margin-block:12px 96px}
          .s3-editor [data-moving]{opacity:.55}.s3-editor [data-drop-before]{box-shadow:0 -3px var(--accent)}
          .s3-editor [data-drop-after]{box-shadow:0 3px var(--accent)}.s3-editor [data-drop-group]{outline:2px solid var(--accent)}
          .s3-editor .s3-items{min-height:34px}.s3-editor .s3-controls label{display:inline-flex;align-items:center;gap:6px;flex-wrap:wrap;max-width:100%}
          .s3-editor select{max-width:100%;min-width:0}
          .s3-editor input[data-smooth-width]{width:5em;max-width:100%;height:32px;padding:0 10px;border-radius:10px;border:1px solid var(--border-hover);color:var(--text);background:var(--control-bg);font-variant-numeric:tabular-nums}
          .s3-editor input[aria-invalid=true]{outline:2px solid var(--accent)}
          .s3-editor .s3-footer{position:sticky;bottom:0;display:flex;align-items:center;flex-wrap:wrap;gap:8px;border-top:1px solid var(--border);background:var(--panel-bg);padding:12px 0;z-index:1}
          .s3-editor .s3-footer .row-desc{flex:1 1 200px;overflow-wrap:anywhere}.s3-editor .s3-hint{padding:8px 0}
        </style>
        <p class="row-desc s3-hint" id="smoothEditorKeys">${uiText(
          '拖动手柄排序。模块手柄 ↑↓ 同区移动，←→ 换区，Home/End 移到首尾；分区手柄方向键换区顺序。Ctrl/Cmd+Z 撤销，Esc 取消。Tab 可访问全部操作。',
          '拖曳控制柄排序。模組控制柄 ↑↓ 同區移動，←→ 換區，Home/End 移到首尾；分區控制柄方向鍵調整分區順序。Ctrl/Cmd+Z 復原，Esc 取消。Tab 可存取全部操作。',
          'Drag handles to reorder. On a module handle: ↑↓ reorder, ←→ change section, Home/End move to either end. Arrow keys reorder section handles. Ctrl/Cmd+Z undoes; Escape cancels. All controls are reachable with Tab.')}</p>
        <div class="s3-groups">${shown.order.map((section,position) => {
          const label = uiText(...smoothSectionNames[section]);
          const group = shown.items.filter(item => item.section === section);
          return `<section class="s3-group" data-smooth-section="${section}" ${editable ? 'data-movable' : ''} aria-label="${esc(label)}">
            <header class="s3-head">${smoothButton('↔',`data-smooth-drag="section" aria-label="${esc(label)} · ${esc(uiText('移动分区','移動分區','Move section'))}" aria-describedby="smoothEditorKeys"`,editable)}
              <strong>${esc(positions[position])} · ${esc(label)}</strong>
              ${smoothButton('←',`data-smooth-move="-1" aria-label="${esc(label)} · ${esc(uiText('前移','前移','Move earlier'))}"`,editable && position > 0)}
              ${smoothButton('→',`data-smooth-move="1" aria-label="${esc(label)} · ${esc(uiText('后移','後移','Move later'))}"`,editable && position < 2)}</header>
            <div class="s3-items" data-smooth-items="${section}" role="list">${group.map((item,index) => {
              const name = Object.hasOwn(smoothModuleNames,item.module) ? uiText(...smoothModuleNames[item.module]) : item.module;
              const visible = !shown.hidden.includes(item.module);
              const widthEdit = smoothWidthEdits.get(item.module);
              const width = widthEdit?.text ?? String(item.width);
              return `<article class="s3-item" data-smooth-item="${esc(item.module)}" ${visible ? '' : 'data-hidden'} role="listitem">
                <div class="s3-head">${smoothButton('↕',`data-smooth-drag="item" aria-label="${esc(name)} · ${esc(uiText('移动模块','移動模組','Move module'))}" aria-describedby="smoothEditorKeys"`,editable)}
                  <strong>${esc(name)}</strong><span class="row-desc">${visible ? uiText('显示','顯示','Shown') : uiText('隐藏','隱藏','Hidden')}</span>
                  <button type="button" class="lume-switch" role="switch" data-smooth-module="${esc(item.module)}" aria-label="${esc(uiText('显示','顯示','Show'))} · ${esc(name)}" aria-checked="${visible}" ${editable ? '' : 'disabled'}></button>
                  ${smoothButton(uiText('移除','移除','Remove'),'data-smooth-op="remove"',editable)}</div>
                <div class="s3-controls">
                  ${smoothButton('↑',`data-smooth-op="earlier" aria-label="${esc(name)} · ${esc(uiText('前移','前移','Move earlier'))}"`,editable && index > 0)}
                  ${smoothButton('↓',`data-smooth-op="later" aria-label="${esc(name)} · ${esc(uiText('后移','後移','Move later'))}"`,editable && index < group.length-1)}
                  <label>${uiText('分区','分區','Section')}<select data-smooth-item-section aria-label="${esc(name)} · ${esc(uiText('分区','分區','Section'))}" ${editable ? '' : 'disabled'}>${shown.order.map(key => `<option value="${key}" ${key === section ? 'selected' : ''}>${esc(uiText(...smoothSectionNames[key]))}</option>`).join('')}</select></label>
                  <label>${uiText('宽度 DIP（0 自动）','寬度 DIP（0 自動）','Width DIP (0 auto)')}<input type="text" inputmode="numeric" pattern="[0-9]+" data-smooth-width value="${esc(width)}" aria-invalid="${smoothWidthValue(width) === null}" aria-label="${esc(name)} · ${esc(uiText('宽度','寬度','Width'))}" ${editable ? '' : 'disabled'}></label>
                  ${smoothButton(uiText('应用','套用','Apply'),'data-smooth-op="width"',editable)}
                  <label><input type="checkbox" data-smooth-compact ${item.compact ? 'checked' : ''} ${editable ? '' : 'disabled'}>${uiText('紧凑','緊湊','Compact')}</label>
                </div></article>`;
            }).join('') || `<p class="row-desc">${uiText('空分区，可添加或拖入模块。','空分區，可新增或拖入模組。','Empty section. Add a module or drag one here.')}</p>`}</div>
            <div class="s3-add"><select data-smooth-add-select="${section}" aria-label="${esc(label)} · ${esc(uiText('可添加模块','可新增模組','Available modules'))}" ${editable && available.length ? '' : 'disabled'}>${available.map(module => `<option value="${module}">${esc(uiText(...smoothModuleNames[module]))}</option>`).join('') || `<option>${uiText('已添加全部模块','已新增全部模組','All modules added')}</option>`}</select>
              ${smoothButton(uiText('添加模块','新增模組','Add module'),`data-smooth-op="add" data-smooth-add-section="${section}"`,editable && available.length > 0)}</div>
          </section>`;
        }).join('')}</div>
        <p class="row-desc">${shown.items.every(item => shown.hidden.includes(item.module))
          ? uiText('当前没有可见模块；保存后保留 Dock 编辑入口。','目前沒有可見模組；儲存後保留 Dock 編輯入口。','No visible modules. Saving keeps the Dock edit entry.')
          : uiText('隐藏会保留条目和设置；移除会从布局中删除条目，撤销可还原。','隱藏會保留項目和設定；移除會從佈局中刪除項目，復原可還原。','Hide keeps the item and its settings. Remove deletes the layout item; Undo restores it.')}</p>
        <footer class="s3-footer"><p class="row-desc" role="status" aria-live="polite" data-smooth-status>${esc(smoothStatus(state))}</p><div class="surface-actions">
          ${smoothButton(uiText('撤销','復原','Undo'),'data-smooth-action="undo"',canUndo)}
          ${smoothButton(uiText('恢复默认布局','恢復預設佈局','Restore default layout'),'data-smooth-action="default"',editable)}
          ${smoothButton(uiText('取消','取消','Cancel'),'data-smooth-action="cancel"',hasEdits && !smoothSaving)}
          ${smoothButton(uiText('保存布局','儲存佈局','Save layout'),'data-smooth-action="save"',!!smoothDraft && editable && !pending)}
        </div></footer>
      </section>`;
  }

  async function editSmoothLayout(action) {
    if (smoothSaving || smoothInputBlocked()) return false;
    smoothStopGesture();
    if (action === 'cancel') {
      smoothDraft = null;
      smoothHistory.length = 0;
      smoothHistoryRevision = null;
      smoothWidthEdits.clear();
      smoothRefresh('[data-smooth-action="default"]');
      return true;
    }
    if (action === 'undo') return undoSmoothLayout();
    if (action === 'default') {
      const changed = setSmoothDraft(smoothSections,[],smoothDefaultItems());
      smoothWidthEdits.clear();
      smoothRefresh('[data-smooth-action="default"]');
      return changed;
    }
    const state = smoothState();
    if (action !== 'save' || !smoothDraft || !state.editable || smoothWidthEdits.size) return false;
    const payload = smoothRead(smoothDraft);
    smoothSaving = true;
    smoothRefresh();
    try {
      const result = await rpc('saveSmoothLayout',payload);
      const acknowledged = result?.state?.dock?.smoothLayout;
      const checked = smoothRead(acknowledged);
      const liveRevision = S?.dock?.smoothLayout?.revision;
      const superseded = liveRevision !== payload.revision && liveRevision !== acknowledged?.revision;
      const accepted = !superseded && !!result?.ok && Array.isArray(acknowledged?.items)
        && !!checked && checked.revision !== payload.revision
        && smoothEqual({...checked,revision:payload.revision},payload);
      if (accepted) {
        smoothDraft = null;
        smoothHistory.length = 0;
        smoothHistoryRevision = null;
      }
      if (result?.state && !superseded) syncState(result.state);
      toast(accepted ? uiText('已保存 Smooth 布局','已儲存 Smooth 佈局','Smooth layout saved')
        : superseded ? uiText('保存期间布局已更新，已保留草稿。取消可查看最新布局。','儲存期間佈局已更新，已保留草稿。取消可查看最新佈局。','Layout changed while saving. Your draft is intact; cancel to view the latest layout.')
        : result?.ok ? uiText('保存回执与草稿不一致，已保留草稿。','儲存回執與草稿不一致，已保留草稿。','Save acknowledgement differs from the draft. Your draft is intact.')
        : uiText('保存失败，已保留草稿。','儲存失敗，已保留草稿。','Save failed. Your draft is intact.'));
      return accepted;
    } catch {
      toast(uiText('保存失败，已保留草稿。','儲存失敗，已保留草稿。','Save failed. Your draft is intact.'));
      return false;
    } finally {
      smoothSaving = false;
      smoothRefresh('[data-smooth-action="default"]');
    }
  }

  function smoothConsume(event) {
    event.preventDefault();
    event.stopImmediatePropagation();
  }

  function smoothDiscardWidthEdits() {
    if (!smoothWidthEdits.size) return;
    smoothWidthEdits.clear();
    smoothRefresh();
  }

  function smoothHandleKey(event) {
    const root = event.target?.closest?.('[data-smooth-editor]');
    if (!root || !smoothOnPage()) return;
    if (smoothInputBlocked(event)) {
      if (event.isComposing || event.keyCode === 229 || smoothComposing) event.stopImmediatePropagation();
      else smoothConsume(event);
      return;
    }
    if (smoothGesture && event.key === 'Escape') {
      smoothConsume(event);
      smoothStopGesture();
      return;
    }
    const input = event.target.closest('[data-smooth-width]');
    if (input) {
      if (event.key === 'Escape' && !event.altKey && !event.ctrlKey && !event.metaKey) {
        smoothConsume(event);
        const moduleId = input.closest('[data-smooth-item]').dataset.smoothItem;
        smoothWidthEdits.delete(moduleId);
        smoothRefresh(smoothItemSelector(moduleId,' [data-smooth-width]'));
      } else if (event.key === 'Enter' && !event.altKey && !event.ctrlKey && !event.metaKey) {
        smoothConsume(event);
        if (!event.repeat) commitSmoothWidth(input);
      }
      return;
    }
    if (event.target.closest('input,textarea,select,[contenteditable]:not([contenteditable="false"])')) return;
    if (event.altKey || event.shiftKey) return;
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'z') {
      smoothConsume(event);
      if (!event.repeat && !smoothWidthEdits.size) undoSmoothLayout();
      return;
    }
    if (event.ctrlKey || event.metaKey) return;
    if (event.key === 'Escape') {
      smoothConsume(event);
      if (!event.repeat) void editSmoothLayout('cancel');
      return;
    }
    const handle = event.target.closest('[data-smooth-drag]');
    if (!handle || !['ArrowUp','ArrowDown','ArrowLeft','ArrowRight','Home','End','Delete'].includes(event.key)) return;
    smoothConsume(event);
    if (event.repeat || !smoothState().editable || smoothWidthEdits.size) return;
    const current = smoothState().current;
    const section = handle.closest('[data-smooth-section]').dataset.smoothSection;
    if (handle.dataset.smoothDrag === 'section') {
      const offset = {ArrowLeft:-1,ArrowUp:-1,ArrowRight:1,ArrowDown:1}[event.key];
      if (offset) smoothMoveSectionTo(section,current.order.indexOf(section)+offset);
      else if (event.key === 'Home' || event.key === 'End') smoothMoveSectionTo(section,event.key === 'Home' ? 0 : 2);
      return;
    }
    const moduleId = handle.closest('[data-smooth-item]').dataset.smoothItem;
    const group = current.items.filter(item => item.section === section);
    const index = group.findIndex(item => item.module === moduleId);
    if (event.key === 'Delete') removeSmoothModule(moduleId);
    else if (event.key === 'ArrowLeft' || event.key === 'ArrowRight') {
      const next = current.order[current.order.indexOf(section)+(event.key === 'ArrowLeft' ? -1 : 1)];
      if (next) moveSmoothModule(moduleId,next,current.items.filter(item => item.section === next).length);
    } else moveSmoothModule(moduleId,section,event.key === 'Home' ? 0 : event.key === 'End' ? group.length-1
      : index + (event.key === 'ArrowUp' ? -1 : 1));
  }

  function smoothHandleClick(event) {
    const root = event.target?.closest?.('[data-smooth-editor]');
    if (!root) return;
    const control = event.target.closest('button');
    if (!control) return;
    const legacy = control.matches('[data-smooth-module],[data-smooth-move],[data-smooth-action]');
    const operation = control.dataset.smoothOp;
    if (!legacy && !operation && !control.hasAttribute('data-smooth-drag')) return;
    smoothConsume(event);
    if (!smoothOnPage() || smoothInputBlocked(event) || Date.now() < smoothClickUntil || control.disabled) return;
    if (smoothWidthEdits.size && operation !== 'width' && !['cancel','default'].includes(control.dataset.smoothAction)) {
      root.querySelector('[data-smooth-width][aria-invalid="true"]')?.focus({preventScroll:true});
      return;
    }
    if (control.hasAttribute('data-smooth-module')) toggleSmoothModule(control.dataset.smoothModule);
    else if (control.hasAttribute('data-smooth-move')) moveSmoothSection(control.closest('[data-smooth-section]'),Number(control.dataset.smoothMove));
    else if (control.hasAttribute('data-smooth-action')) void editSmoothLayout(control.dataset.smoothAction);
    else if (operation === 'add') {
      const section = control.dataset.smoothAddSection;
      addSmoothModule(root.querySelector(`[data-smooth-add-select="${section}"]`)?.value,section);
    } else if (operation) {
      const row = control.closest('[data-smooth-item]');
      const moduleId = row?.dataset.smoothItem;
      if (operation === 'remove') removeSmoothModule(moduleId);
      else if (operation === 'width') commitSmoothWidth(row.querySelector('[data-smooth-width]'));
      else {
        const current = smoothState().current;
        const item = current?.items.find(entry => entry.module === moduleId);
        if (!item) return;
        const group = current.items.filter(entry => entry.section === item.section);
        moveSmoothModule(moduleId,item.section,group.indexOf(item)+(operation === 'earlier' ? -1 : 1));
      }
    }
  }

  function smoothHandleChange(event) {
    const root = event.target?.closest?.('[data-smooth-editor]');
    if (!root) return;
    const input = event.target;
    if (!input.matches('[data-smooth-item-section],[data-smooth-compact],[data-smooth-width]')) return;
    event.stopImmediatePropagation();
    if (input.hasAttribute('data-smooth-width')) return;
    if (!smoothOnPage() || smoothInputBlocked(event) || !smoothState().editable || smoothWidthEdits.size) {
      smoothRefresh();
      return;
    }
    const moduleId = input.closest('[data-smooth-item]').dataset.smoothItem;
    if (input.hasAttribute('data-smooth-item-section')) {
      const group = smoothState().current.items.filter(item => item.section === input.value && item.module !== moduleId);
      moveSmoothModule(moduleId,input.value,group.length);
    } else if (updateSmoothModule(moduleId,'compact',input.checked)) {
      smoothRefresh(smoothItemSelector(moduleId,' [data-smooth-compact]'));
    }
  }

  function smoothClearDrop() {
    document.querySelectorAll('[data-smooth-editor] [data-drop-before],[data-smooth-editor] [data-drop-after],[data-smooth-editor] [data-drop-group]')
      .forEach(node => ['data-drop-before','data-drop-after','data-drop-group'].forEach(attribute => node.removeAttribute(attribute)));
  }

  function smoothStopGesture() {
    const gesture = smoothGesture;
    smoothGesture = null;
    smoothClearDrop();
    if (!gesture) return;
    if (gesture.frame) cancelAnimationFrame(gesture.frame);
    gesture.handle.removeAttribute('data-moving');
    if (gesture.moved) smoothClickUntil = Date.now()+300;
    try {
      if (gesture.handle.hasPointerCapture(gesture.pointerId)) gesture.handle.releasePointerCapture(gesture.pointerId);
    } catch {}
  }

  function smoothDropAt(event, gesture) {
    const target = document.elementFromPoint(event.clientX,event.clientY);
    const root = target?.closest('[data-smooth-editor]');
    const section = target?.closest('[data-smooth-section]');
    if (!root || root !== gesture.root || !section) return null;
    const key = section.dataset.smoothSection;
    if (gesture.kind === 'section') return {section:key,node:section,marker:'data-drop-group'};
    const row = target.closest('[data-smooth-item]');
    const moduleId = row?.dataset.smoothItem;
    const group = smoothState().current.items.filter(item => item.section === key && item.module !== gesture.moduleId);
    if (moduleId === gesture.moduleId) return null;
    if (!row) return {section:key,index:group.length,node:section,marker:'data-drop-group'};
    const index = group.findIndex(item => item.module === moduleId);
    if (index < 0) return null;
    const box = row.getBoundingClientRect();
    const after = event.clientY >= box.top + box.height/2;
    return {section:key,index:index+(after ? 1 : 0),node:row,marker:after ? 'data-drop-after' : 'data-drop-before'};
  }

  function smoothHandlePointerDown(event) {
    if (smoothGesture) {
      smoothStopGesture();
      return;
    }
    const handle = event.target?.closest?.('[data-smooth-drag]');
    if (!handle || !smoothOnPage() || handle.disabled || !event.isPrimary || event.button !== 0
      || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey || smoothInputBlocked(event)
      || !smoothState().editable || smoothWidthEdits.size) return;
    const root = handle.closest('[data-smooth-editor]');
    if (!root || handle.isConnected === false) return;
    const state = smoothState();
    smoothGesture = {handle,root,pointerId:event.pointerId,kind:handle.dataset.smoothDrag,
      moduleId:handle.closest('[data-smooth-item]')?.dataset.smoothItem,
      section:handle.closest('[data-smooth-section]').dataset.smoothSection,
      revision:state.layout.revision,current:state.current,x:event.clientX,y:event.clientY,moved:false};
    try { handle.setPointerCapture(event.pointerId); }
    catch { smoothStopGesture(); }
  }

  function smoothDragFeedback(gesture) {
    smoothClearDrop();
    const drop = smoothDropAt(gesture,gesture);
    if (drop) drop.node.setAttribute(drop.marker,'');
    const body = gesture.root.closest('.settings-body');
    if (!body || gesture.frame || body.scrollHeight <= body.clientHeight) return;
    const bounds = body.getBoundingClientRect();
    const footer = gesture.root.querySelector('.s3-footer').getBoundingClientRect();
    const {clientX,clientY} = gesture;
    if (clientX < bounds.left || clientX >= bounds.right || clientY < bounds.top || clientY >= bounds.bottom) return;
    const margin = Math.min(42,bounds.height/4);
    const upper = clientY - bounds.top;
    const lower = Math.min(footer.top,bounds.bottom) - clientY;
    const speed = upper < margin ? -1 + upper/margin : lower < margin ? 1 - Math.max(0,lower)/margin : 0;
    if (!speed || (speed < 0 ? body.scrollTop <= 0 : body.scrollTop + body.clientHeight >= body.scrollHeight-1)) {
      gesture.lastScroll = null;
      return;
    }
    gesture.frame = requestAnimationFrame(now => {
      gesture.frame = 0;
      if (gesture !== smoothGesture) return;
      if (!gesture.handle.isConnected || !smoothOnPage() || document.hidden) return smoothStopGesture();
      const elapsed = Math.min(40,Math.max(0,now - (gesture.lastScroll ?? now)));
      gesture.lastScroll = now;
      const next = body.scrollTop + (gesture.remainder || 0) + speed * elapsed * .85;
      body.scrollTop = next;
      gesture.remainder = next - body.scrollTop;
      smoothDragFeedback(gesture);
    });
  }

  function smoothHandlePointerMove(event) {
    const gesture = smoothGesture;
    if (!gesture || event.pointerId !== gesture.pointerId) return;
    const state = smoothState();
    if (!gesture.handle.isConnected || !smoothOnPage() || smoothInputBlocked(event) || !state.editable
      || state.layout.revision !== gesture.revision || !smoothEqual(gesture.current,state.current)
      || event.buttons !== 1 || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) {
      smoothStopGesture();
      return;
    }
    if (!gesture.moved && Math.hypot(event.clientX-gesture.x,event.clientY-gesture.y) < 6) return;
    gesture.moved = true;
    gesture.handle.setAttribute('data-moving','');
    event.preventDefault();
    gesture.clientX = event.clientX;
    gesture.clientY = event.clientY;
    smoothDragFeedback(gesture);
  }

  function smoothHandlePointerUp(event) {
    const gesture = smoothGesture;
    if (!gesture || event.pointerId !== gesture.pointerId) return;
    const state = smoothState();
    const valid = event.type === 'pointerup' && event.button === 0 && gesture.moved && gesture.handle.isConnected
      && smoothOnPage() && !smoothInputBlocked(event) && state.editable && state.layout.revision === gesture.revision
      && smoothEqual(gesture.current,state.current) && !event.altKey && !event.ctrlKey && !event.metaKey && !event.shiftKey;
    const drop = valid ? smoothDropAt(event,gesture) : null;
    smoothStopGesture();
    if (!drop) return;
    event.preventDefault();
    if (gesture.kind === 'section') smoothMoveSectionTo(gesture.section,state.current.order.indexOf(drop.section));
    else moveSmoothModule(gesture.moduleId,drop.section,drop.index);
  }

  function smoothLayoutChanged(layout) {
    smoothStopGesture();
    smoothWidthEdits.clear();
    S.dock.smoothLayout = layout;
    if (!smoothDraft && smoothHistoryRevision !== layout?.revision) {
      smoothHistory.length = 0;
      smoothHistoryRevision = null;
    }
    smoothRefresh();
  }

  document.addEventListener('click',smoothHandleClick,true);
  document.addEventListener('change',smoothHandleChange,true);
  document.addEventListener('keydown',smoothHandleKey,true);
  document.addEventListener('input',event => {
    if (event.target?.matches?.('[data-smooth-width]') && !smoothInputBlocked(event)) smoothWidthInput(event.target);
  },true);
  document.addEventListener('compositionstart',() => {
    smoothComposing = true;
    smoothStopGesture();
  },true);
  document.addEventListener('compositionend',event => {
    smoothComposing = false;
    smoothCompositionUntil = Date.now()+80;
    if (event.target?.matches?.('[data-smooth-width]')) smoothWidthInput(event.target);
  },true);
  document.addEventListener('pointerdown',smoothHandlePointerDown,true);
  document.addEventListener('pointermove',smoothHandlePointerMove,{capture:true,passive:false});
  document.addEventListener('pointerup',smoothHandlePointerUp,true);
  document.addEventListener('pointercancel',smoothHandlePointerUp,true);
  document.addEventListener('lostpointercapture',smoothHandlePointerUp,true);
  document.addEventListener('focusout',event => {
    if (event.target?.closest?.('[data-smooth-editor]')
      && !event.relatedTarget?.closest?.('[data-smooth-editor]')) {
      smoothStopGesture();
      smoothDiscardWidthEdits();
    }
  },true);
  document.addEventListener('visibilitychange',() => {
    if (document.hidden) {
      smoothStopGesture();
      smoothComposing = false;
      smoothDiscardWidthEdits();
    }
  });
  window.addEventListener('blur',() => {
    smoothStopGesture();
    smoothComposing = false;
    smoothCompositionUntil = Date.now()+80;
    smoothDiscardWidthEdits();
  });
