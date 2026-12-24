// 项目管理的 Web 交互：项目注册表、新建/打开/迁移工作空间、目录选择与设置页项目列表。

function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function normalizeLocalPath(value) {
  let text = String(value ?? '').trim();
  if (
    (text.startsWith('"') && text.endsWith('"')) ||
    (text.startsWith("'") && text.endsWith("'"))
  ) {
    text = text.slice(1, -1).trim();
  }
  return text;
}

function joinProjectPath(location, name) {
  const trimmed = String(location ?? '').replace(/[\\/]+$/, '');
  if (!trimmed) return name;
  const separator = trimmed.includes('\\') ? '\\' : '/';
  return `${trimmed}${separator}${name}`;
}

function makeIconButton(renderIcon, icon, title, className = '') {
  const button = document.createElement('button');
  button.type = 'button';
  button.className = `agent-icon-button${className ? ` ${className}` : ''}`;
  button.title = title;
  button.setAttribute('aria-label', title);
  button.append(renderIcon(icon, 14));
  return button;
}

export function createDirectoryPicker({ ui, renderIcon }) {
  async function fetchDirectory(path) {
    const raw = path
      ? await ui.invoke('list_directories', { path }, { timeoutMs: 15000 })
      : await ui.invoke('list_directories', {}, { timeoutMs: 15000 });
    return JSON.parse(raw);
  }

  function open({
    title = '选择目录',
    hint = '',
    initialPath = '',
    shortcutLabel = '默认位置',
    shortcutPath = '',
    confirmLabel = '选择此目录',
    onChoose = null,
  }) {
    return new Promise((resolve) => {
      const state = {
        path: '',
        parent: null,
        entries: [],
        truncated: false,
        loading: true,
        confirming: false,
        error: '',
      };
      let closed = false;
      const backdrop = el('div', 'agent-picker-backdrop');
      backdrop.setAttribute('role', 'dialog');
      backdrop.setAttribute('aria-modal', 'true');
      const dialog = el('div', 'agent-picker');
      const head = el('div', 'agent-picker-head');
      head.append(el('div', 'agent-picker-title', title));
      const close = makeIconButton(renderIcon, 'close', '关闭', 'agent-picker-close');
      head.append(close);
      dialog.append(head);
      if (hint) dialog.append(el('div', 'agent-picker-hint', hint));

      const toolbar = el('div', 'agent-picker-toolbar');
      const up = el('button', 'agent-picker-button', '上一级');
      up.type = 'button';
      const pathInput = document.createElement('input');
      pathInput.type = 'text';
      pathInput.className = 'agent-dialog-input agent-picker-path';
      pathInput.placeholder = '输入绝对路径';
      pathInput.setAttribute('aria-label', '目录路径');
      const go = el('button', 'agent-picker-button', '转到');
      go.type = 'button';
      toolbar.append(up, pathInput, go);
      let shortcut = null;
      if (shortcutPath) {
        shortcut = el('button', 'agent-picker-button', shortcutLabel);
        shortcut.type = 'button';
        shortcut.title = shortcutPath;
        toolbar.append(shortcut);
      }
      dialog.append(toolbar);

      const list = el('div', 'agent-picker-list');
      dialog.append(list);
      const errorBox = el('div', 'agent-picker-error');
      errorBox.hidden = true;
      dialog.append(errorBox);

      const foot = el('div', 'agent-picker-foot');
      const current = el('div', 'agent-picker-current');
      const actions = el('div', 'agent-picker-actions');
      const cancel = el('button', 'agent-picker-button', '取消');
      cancel.type = 'button';
      const choose = el('button', 'agent-picker-button primary', confirmLabel);
      choose.type = 'button';
      actions.append(cancel, choose);
      foot.append(current, actions);
      dialog.append(foot);
      backdrop.append(dialog);
      document.body.append(backdrop);

      const finish = (value) => {
        if (closed) return;
        closed = true;
        document.removeEventListener('keydown', onKey, true);
        backdrop.remove();
        resolve(value);
      };
      const onKey = (event) => {
        if (event.key !== 'Escape') return;
        event.preventDefault();
        event.stopImmediatePropagation();
        finish(null);
      };
      document.addEventListener('keydown', onKey, true);

      const update = () => {
        up.disabled = !state.parent || state.loading || state.confirming;
        pathInput.disabled = state.loading || state.confirming;
        go.disabled = state.loading || state.confirming;
        if (shortcut) {
          shortcut.disabled = state.loading || state.confirming;
        }
        list.replaceChildren();
        if (state.loading) {
          list.append(el('div', 'agent-picker-empty', '正在读取目录…'));
        } else if (state.entries.length === 0) {
          list.append(el('div', 'agent-picker-empty', '此目录下没有子目录。'));
        } else {
          for (const entry of state.entries) {
            const item = document.createElement('button');
            item.type = 'button';
            item.className = 'agent-picker-entry';
            item.title = entry.path;
            const folder = el('span', 'agent-picker-folder');
            folder.append(renderIcon('folder', 15));
            item.append(folder, el('span', '', entry.name));
            item.addEventListener('click', () => void load(entry.path));
            list.append(item);
          }
        }
        if (state.truncated) {
          list.append(el('div', 'agent-picker-warning', '子目录过多，只显示前 500 项。'));
        }
        errorBox.hidden = !state.error;
        errorBox.textContent = state.error;
        current.textContent = state.path ? `当前目录：${state.path}` : '请选择一个盘符或目录';
        cancel.disabled = state.confirming;
        close.disabled = state.confirming;
        choose.disabled = !state.path || state.loading || state.confirming;
        choose.textContent = state.confirming ? '处理中…' : confirmLabel;
        go.textContent = state.loading ? '读取中…' : '转到';
      };

      const load = async (path, fallbackRoots = false) => {
        state.loading = true;
        state.error = '';
        update();
        try {
          let data;
          try {
            data = await fetchDirectory(path);
          } catch (error) {
            if (fallbackRoots && path) data = await fetchDirectory('');
            else throw error;
          }
          state.path = typeof data.path === 'string' ? data.path : '';
          state.parent = typeof data.parent === 'string' ? data.parent : null;
          state.entries = Array.isArray(data.entries) ? data.entries : [];
          state.truncated = Boolean(data.truncated);
          state.loading = false;
          pathInput.value = state.path;
        } catch (error) {
          state.loading = false;
          state.error = `读取目录失败：${error.message ?? error}`;
        }
        update();
      };

      const goToInput = () => {
        const raw = normalizeLocalPath(pathInput.value);
        if (!raw) {
          state.error = '请输入目录绝对路径。';
          update();
          return;
        }
        void load(raw);
      };

      const chooseCurrent = async (path) => {
        if (!path || state.loading || state.confirming) return;
        if (!onChoose) {
          finish(path);
          return;
        }
        state.confirming = true;
        state.error = '';
        update();
        try {
          await onChoose(path);
          finish(path);
        } catch (error) {
          state.confirming = false;
          state.error = error.message ?? String(error);
          update();
        }
      };

      up.addEventListener('click', () => {
        if (state.parent) void load(state.parent);
      });
      pathInput.addEventListener('keydown', (event) => {
        if (event.key === 'Enter') {
          event.preventDefault();
          event.stopPropagation();
          goToInput();
        }
      });
      go.addEventListener('click', goToInput);
      if (shortcut) {
        shortcut.addEventListener('click', () => void load(shortcutPath));
      }
      const shortcutValue = shortcutPath || '';
      void load(initialPath || shortcutValue, { fallbackRoots: true });
      cancel.addEventListener('click', () => finish(null));
      close.addEventListener('click', () => finish(null));
      backdrop.addEventListener('click', (event) => {
        if (event.target === backdrop) finish(null);
      });
      choose.addEventListener('click', () => void chooseCurrent(state.path));
      update();
    });
  }

  return { open };
}

function openCreateProjectDialog({ defaultLocation, picker, renderIcon }) {
  return new Promise((resolve) => {
    const overlay = el('div', 'agent-dialog-overlay');
    const card = el('div', 'agent-dialog agent-dialog-wide');
    card.setAttribute('role', 'dialog');
    card.setAttribute('aria-modal', 'true');
    const head = el('div', 'agent-dialog-header');
    head.append(el('div', 'agent-dialog-title', '新建项目'));
    const close = makeIconButton(renderIcon, 'close', '关闭', 'agent-dialog-close');
    head.append(close);
    const body = el('div', 'agent-dialog-body');
    body.append(
      el(
        'div',
        'agent-dialog-message',
        '项目目录是所选位置下的同名文件夹，创建时自动初始化 .scratch 目录；位置留空时使用默认项目位置。',
      ),
    );

    const nameField = el('label', 'agent-dialog-field');
    nameField.append(el('span', 'agent-dialog-label', '项目名称'));
    const nameInput = el('input', 'agent-dialog-input');
    nameInput.type = 'text';
    nameInput.placeholder = '例如：my-project';
    nameField.append(nameInput);
    body.append(nameField);

    const locationField = el('label', 'agent-dialog-field');
    locationField.append(el('span', 'agent-dialog-label', '工作空间位置'));
    const locationRow = el('div', 'agent-dialog-path-row');
    const locationInput = el('input', 'agent-dialog-input');
    locationInput.type = 'text';
    locationInput.value = defaultLocation || '';
    locationInput.placeholder = '留空使用默认项目位置';
    const browse = el('button', 'agent-picker-button', '选择目录');
    browse.type = 'button';
    locationRow.append(locationInput, browse);
    locationField.append(locationRow);
    body.append(locationField);

    const preview = el('div', 'agent-dialog-hint');
    body.append(preview);
    const errorBox = el('div', 'agent-dialog-error');
    errorBox.hidden = true;
    body.append(errorBox);

    const footer = el('div', 'agent-dialog-actions');
    const cancel = el('button', 'agent-dialog-button', '取消');
    cancel.type = 'button';
    const confirm = el('button', 'agent-dialog-button primary', '创建项目');
    confirm.type = 'button';
    footer.append(cancel, confirm);
    card.append(head, body, footer);
    overlay.append(card);
    document.body.append(overlay);

    const updatePreview = () => {
      const location = normalizeLocalPath(locationInput.value) || defaultLocation;
      const name = nameInput.value.trim();
      preview.textContent = name
        ? `项目目录：${joinProjectPath(location, name)}`
        : '项目目录：<工作空间位置>/<项目名称>';
    };
    let closed = false;
    const finish = (value) => {
      if (closed) return;
      closed = true;
      document.removeEventListener('keydown', onKey);
      overlay.remove();
      resolve(value);
    };
    const onKey = (event) => {
      if (document.querySelector('.agent-picker-backdrop')) return;
      if (event.key === 'Escape') {
        event.preventDefault();
        finish(null);
      } else if (event.key === 'Enter') {
        event.preventDefault();
        submit();
      }
    };
    const submit = () => {
      const name = nameInput.value.trim();
      if (!name) {
        errorBox.textContent = '项目名不能为空';
        errorBox.hidden = false;
        nameInput.focus();
        return;
      }
      const location = normalizeLocalPath(locationInput.value);
      finish({ name, location });
    };
    document.addEventListener('keydown', onKey);
    nameInput.addEventListener('input', () => {
      errorBox.hidden = true;
      updatePreview();
    });
    locationInput.addEventListener('input', () => {
      errorBox.hidden = true;
      updatePreview();
    });
    browse.addEventListener('click', async () => {
      const picked = await picker.open({
        title: '选择项目位置',
        hint: '选择项目所在父目录；项目将创建在该目录下。',
        initialPath: normalizeLocalPath(locationInput.value) || defaultLocation,
        shortcutLabel: '默认位置',
        shortcutPath: defaultLocation,
        confirmLabel: '选择此目录',
      });
      if (!picked) return;
      locationInput.value = picked;
      errorBox.hidden = true;
      updatePreview();
      nameInput.focus();
    });
    cancel.addEventListener('click', () => finish(null));
    close.addEventListener('click', () => finish(null));
    confirm.addEventListener('click', submit);
    overlay.addEventListener('click', (event) => {
      if (event.target === overlay) finish(null);
    });
    updatePreview();
    nameInput.focus();
  });
}

export function createProjectController({
  ui,
  view,
  panelHost,
  openDialog,
  showError,
  refresh,
  renderSessions,
  renderSelectedProjectContent,
  reloadSettings,
  settingsHeader,
  settingsActionButton,
  renderIcon,
}) {
  const picker = createDirectoryPicker({ ui, renderIcon });

  const notifyProjectRenamed = (project, result) => {
    let newWorkspace = '';
    try {
      newWorkspace = String(JSON.parse(result)?.project?.path ?? '');
    } catch {
      newWorkspace = '';
    }
    if (newWorkspace) panelHost.notifyWorkspaceRenamed(project.path, newWorkspace);
  };

  const openProject = async () => {
    const defaultLocation = view.workspace || '';
    await picker.open({
      title: '打开项目',
      hint: defaultLocation
        ? `选择项目文件夹；缺少 .scratch 时会自动创建（不会移动或复制文件）。默认位置：${defaultLocation}`
        : '选择项目文件夹；缺少 .scratch 时会自动创建（不会移动或复制文件）。',
      initialPath: defaultLocation,
      shortcutLabel: '默认位置',
      shortcutPath: defaultLocation,
      confirmLabel: '打开此项目',
      onChoose: async (path) => {
        const raw = await ui.invoke('project_open', { path }, { timeoutMs: 30000 });
        const data = JSON.parse(raw);
        await refresh();
        if (data?.project?.name) {
          view.selectedProject = data.project.name;
          renderSessions();
          renderSelectedProjectContent();
        }
        await reloadSettings?.();
      },
    });
  };

  const createProject = async () => {
    const defaultLocation = view.workspace || '';
    const result = await openCreateProjectDialog({
      defaultLocation,
      picker,
      renderIcon,
    });
    if (!result) return;
    try {
      const raw = await ui.invoke(
        'project_create',
        result.location
          ? { name: result.name, location: result.location }
          : { name: result.name },
        { timeoutMs: 30000 },
      );
      const data = JSON.parse(raw);
      await refresh();
      if (data?.project?.name) {
        view.selectedProject = data.project.name;
        renderSessions();
        renderSelectedProjectContent();
      }
      await reloadSettings?.();
    } catch (error) {
      showError(`新建项目失败：${error.message ?? error}`);
    }
  };

  const revealProject = async (project) => {
    try {
      await ui.invoke('project_reveal', { name: project.name }, { timeoutMs: 15000 });
    } catch (error) {
      showError(`打开项目文件夹失败：${error.message ?? error}`);
    }
  };

  const renameProject = async (project) => {
    if (view.running) return;
    const result = await openDialog({
      title: '重命名项目',
      message: '会重命名项目文件夹并同步更新该项目下会话的 workspace 路径。',
      input: true,
      defaultValue: project.name,
      placeholder: '项目文件夹名',
      confirmTitle: '保存',
    });
    if (!result.confirmed) return;
    const newName = result.value.trim();
    if (!newName) {
      showError('项目名不能为空');
      return;
    }
    try {
      const renamed = await ui.invoke(
        'project_rename',
        { name: project.name, new_name: newName },
        { timeoutMs: 30000 },
      );
      notifyProjectRenamed(project, renamed);
      await refresh();
      await reloadSettings?.();
    } catch (error) {
      showError(`重命名项目失败：${error.message ?? error}`);
    }
  };

  const migrateProject = async (project) => {
    if (view.running) return;
    const defaultLocation = view.workspace || '';
    const location = await picker.open({
      title: '迁移工作空间',
      hint: `当前项目：${project.name}\n当前目录：${project.path}\n选择新的父位置，项目将迁移到所选位置下的“${project.name}”目录。`,
      initialPath: defaultLocation,
      shortcutLabel: '默认位置',
      shortcutPath: defaultLocation,
      confirmLabel: '选择此位置',
    });
    if (!location) return;
    const target = joinProjectPath(location, project.name);
    const result = await openDialog({
      title: '迁移工作空间',
      message: `将项目“${project.name}”\n从：${project.path}\n迁移到：${target}\n\n会移动项目文件夹并同步更新该项目下会话的 workspace 路径。`,
      confirmIcon: 'handoff',
      confirmTitle: '迁移',
    });
    if (!result.confirmed) return;
    try {
      const raw = await ui.invoke(
        'project_migrate',
        { name: project.name, location },
        { timeoutMs: 120000 },
      );
      notifyProjectRenamed(project, raw);
      await refresh();
      await reloadSettings?.();
    } catch (error) {
      showError(`迁移项目工作空间失败：${error.message ?? error}`);
    }
  };

  const migrateUngrouped = async (group) => {
    if (view.running) return;
    const knownProjects = new Set((view.projects ?? []).map((project) => project.name));
    const ungroupedSessions = (view.sessions ?? []).filter(
      (session) => !session.project || !knownProjects.has(session.project),
    );
    const sourceSessions = ungroupedSessions.length > 0 ? ungroupedSessions : group.sessions ?? [];
    const workspaces = [
      ...new Set(
        sourceSessions
          .map((session) => String(session.workspace ?? '').replace(/[\\/]+$/, ''))
          .filter(Boolean),
      ),
    ].sort();
    if (workspaces.length === 0) {
      showError('未分组会话没有可迁移的工作空间');
      return;
    }
    const defaultLocation = view.workspace || '';
    const location = await picker.open({
      title: '迁移工作空间',
      hint: `未分组会话的遗留工作空间：\n${workspaces.join('\n')}\n选择新的父位置，各工作空间会迁移到所选位置下的同名目录；迁移后的目录都会登记为项目，缺少 .scratch 时自动创建。`,
      initialPath: defaultLocation,
      shortcutLabel: '默认位置',
      shortcutPath: defaultLocation,
      confirmLabel: '选择此位置',
    });
    if (!location) return;
    const targets = workspaces
      .map((path) => {
        const name = path.split(/[\\/]/).pop() || path;
        return `${path}\n→ ${joinProjectPath(location, name)}`;
      })
      .join('\n');
    const result = await openDialog({
      title: '迁移工作空间',
      message: `迁移未分组会话的工作空间：\n${targets}\n\n会移动工作空间目录并同步更新未分组会话的 workspace 路径；每个迁移后的目录都会登记为项目并归组（缺少 .scratch 时自动创建）。`,
      confirmIcon: 'handoff',
      confirmTitle: '迁移',
    });
    if (!result.confirmed) return;
    try {
      const raw = await ui.invoke(
        'ungrouped_migrate',
        { location },
        { timeoutMs: 120000 },
      );
      const data = JSON.parse(raw);
      for (const item of data?.workspaces ?? []) {
        if (item?.from && item?.to) panelHost.notifyWorkspaceRenamed(item.from, item.to);
      }
      await refresh();
      await reloadSettings?.();
    } catch (error) {
      showError(`迁移未分组工作空间失败：${error.message ?? error}`);
    }
  };

  const deleteProject = async (project) => {
    if (view.running) return;
    const result = await openDialog({
      title: '删除项目',
      message: `删除项目“${project.name}”？默认只从项目注册表移除，项目目录、.scratch、会话与其它数据都会保留，下次打开项目时数据仍然完整；勾选下方选项会删除项目 .scratch 与项目内会话数据（项目目录没有其它文件时删除整个目录）。此操作不可恢复。`,
      checkboxLabel: '同时删除项目信息（.scratch）',
      checkboxDefault: false,
      confirmIcon: 'trash',
      confirmTitle: '删除项目',
      danger: true,
    });
    if (!result.confirmed) return;
    try {
      await ui.invoke(
        'project_delete',
        { name: project.name, delete_scratch: Boolean(result.checked) },
        { timeoutMs: 60000 },
      );
      await refresh();
      await reloadSettings?.();
    } catch (error) {
      showError(`删除项目失败：${error.message ?? error}`);
    }
  };

  const renderProjectsTab = (dom, data) => {
    const defaultLocation = data.root || view.workspace || '';
    dom.content.append(
      settingsHeader(
        '项目管理',
        `项目是包含 .scratch 目录的文件夹，名称唯一，可位于任意位置。${defaultLocation ? `默认项目位置：${defaultLocation}` : ''}`,
        [
          settingsActionButton('folderOpen', '打开项目', () => openProject()),
          settingsActionButton('folderPlus', '新建项目', () => createProject()),
        ],
      ),
    );
    const list = el('div', 'agent-settings-list');
    for (const project of data.projects ?? []) {
      const card = el('div', 'agent-settings-card');
      const info = el('div', 'agent-settings-card-info');
      info.append(
        el('div', 'agent-settings-card-title', project.name),
        el('div', 'agent-settings-card-desc', project.path),
        el('div', 'agent-settings-card-meta', `${project.session_count ?? 0} 个会话`),
      );
      const actions = el('div', 'agent-settings-actions');
      actions.append(
        settingsActionButton('edit', '重命名项目', () => renameProject(project)),
        settingsActionButton('handoff', '迁移工作空间', () => migrateProject(project)),
        settingsActionButton('trash', '删除项目', () => deleteProject(project)),
      );
      card.append(info, actions);
      list.append(card);
    }
    if (!(data.projects ?? []).length) {
      list.append(el('div', 'agent-settings-empty', '暂无项目，点击右上角新建或打开项目'));
    }
    dom.content.append(list);
  };

  return {
    openProject,
    createProject,
    revealProject,
    renameProject,
    migrateProject,
    migrateUngrouped,
    deleteProject,
    renderProjectsTab,
  };
}
