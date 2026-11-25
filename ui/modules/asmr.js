(() => {
  window.MoeKooModules.register({
    id: "asmr",
    views: ["asmr"],
    navItems: [{ view: "asmr", label: "ASMR", icon: "headphones", shortcut: "4" }],
    actions: ["asmr-account", "asmr-logout", "reload-asmr", "asmr-prev", "asmr-next", "asmr-open-work", "asmr-back", "asmr-play-track"],
    forms: ["asmr-search-form", "asmr-login-form"],
    changes: ["asmr-order", "asmr-sort", "asmr-subtitle-only", "asmr-auto-translate"],
    create(ctx) {
      const s = {
        keyword: "", items: [], total: 0, page: 1, pageSize: 20,
        order: "create_date", sort: "desc", subtitleOnly: false,
        loading: false, loaded: false, request: 0, error: null,
        detail: null, detailLoading: false, preparingTrack: null, detailRequest: 0,
        auth: null, authLoading: false, authRequest: null, loginLoading: false,
        player: null, autoTranslate: true,
      };
function asmrUserName(auth) {
  return auth?.user?.nickname || auth?.user?.name || auth?.user?.username || "ASMR 用户";
}

function asmrWorkId(work) {
  return String(work.id ?? work.sourceId ?? work.workId ?? "");
}

function asmrCoverUrl(work) {
  return work?.coverUrl || work?.mainCoverUrl || work?.cover || work?.thumbnail || "";
}

function asmrTrackPath(track) {
  return track?.path || track?.title || track?.name || "";
}

function asmrTrackSubtitle(track) {
  const subtitle = track?.subtitle;
  return track?.subtitlePath || (typeof subtitle === "string" ? subtitle : subtitle?.path) || "";
}

function asmrDetailTracks() {
  return s.detail?.tracks || s.detail?.audioTracks || [];
}

function asmrHeroHtml() {
  const user = s.auth?.user;
  return `<section class="asmr-hero">
    <div class="asmr-hero-copy"><span class="asmr-kicker">ASMR · LOCAL PLAYER</span><h2>把喜欢的声音留在本地</h2><p>浏览作品、缓存音轨并在应用内播放；自动匹配字幕，按需翻译为简体中文。</p><div class="asmr-trust-row"><span>${icon("headphones")}本地缓存播放</span><span>${icon("subtitles")}VTT / SRT / LRC / ASS</span><span>${icon("sparkles")}自动字幕翻译</span></div></div>
    <button class="asmr-account-card" data-action="asmr-account"><span class="asmr-account-avatar">${icon(user ? "check" : "user")}</span><span><strong>${escapeHtml(user ? asmrUserName(s.auth) : "连接 ASMR 账号")}</strong><small>${escapeHtml(s.auth?.error || (user ? "令牌已保存在系统凭据管理器" : "登录与 Bangumi 相互独立"))}</small></span>${icon("chevron-right")}</button>
  </section>`;
}

function asmrCard(work) {
  const id = asmrWorkId(work);
  const title = work.title || work.name || "未命名作品";
  const subtitle = work.hasSubtitle || work.subtitle ? "含字幕" : "作品";
  return `<article class="asmr-work-card" tabindex="0" role="button" data-action="asmr-open-work" data-id="${id}" aria-label="查看 ${escapeHtml(title)}">
    <div class="asmr-work-cover"><div class="asmr-cover-fallback">${icon("headphones")}</div>${asmrCoverUrl(work) ? `<img alt="" loading="lazy" data-cover-url="${escapeHtml(asmrCoverUrl(work))}" />` : ""}<span class="asmr-cover-badge">${work.nsfw ? "R18" : "ASMR"}${work.hasSubtitle || work.subtitle ? " · 字幕" : ""}</span></div>
    <div class="asmr-work-copy"><strong title="${escapeHtml(title)}">${escapeHtml(title)}</strong><span>${escapeHtml(work.releaseDate || work.createDate || work.date || "日期未知")} · ${escapeHtml(subtitle)}</span></div>
  </article>`;
}

function asmrBrowseHtml() {
  const totalPages = Math.max(1, Math.ceil(s.total / s.pageSize));
  const cards = s.items.length
    ? `<section class="asmr-work-grid">${s.items.map(asmrCard).join("")}</section>`
    : s.loading
      ? skeletonGrid(10)
      : `<section class="empty-state"><div class="empty-illustration">${icon("headphones")}</div><h2>没有找到 ASMR 作品</h2><p>换个关键词，或关闭“仅看有字幕”后再试。</p></section>`;
  return `${asmrHeroHtml()}
    <section class="asmr-filter-panel"><form id="asmr-search-form" class="asmr-search-row"><label class="search-field">${icon("search")}<input name="keyword" type="search" placeholder="搜索标题、作者或关键词…" value="${escapeHtml(s.keyword)}" /></label><button class="button primary" type="submit">${icon("search")}搜索</button></form>
      <div class="asmr-filter-options"><label>排序<select id="asmr-order"><option value="create_date" ${s.order === "create_date" ? "selected" : ""}>最近收录</option><option value="release" ${s.order === "release" ? "selected" : ""}>发行日期</option><option value="dl_count" ${s.order === "dl_count" ? "selected" : ""}>下载次数</option><option value="rate" ${s.order === "rate" ? "selected" : ""}>评分</option></select></label><label>方向<select id="asmr-sort"><option value="desc" ${s.sort === "desc" ? "selected" : ""}>降序</option><option value="asc" ${s.sort === "asc" ? "selected" : ""}>升序</option></select></label><label class="asmr-checkbox"><input id="asmr-subtitle-only" type="checkbox" ${s.subtitleOnly ? "checked" : ""} />仅看有字幕</label></div>
    </section>
    ${s.error ? onlineErrorBanner(s.error, "reload-asmr") : ""}
    <div class="section-heading"><div><h2>${s.keyword ? `“${escapeHtml(s.keyword)}”的搜索结果` : "发现声音作品"}</h2><p>共 ${number(s.total)} 项 · 第 ${s.page} / ${totalPages} 页</p></div><div class="pagination"><button class="icon-button" data-action="asmr-prev" ${s.page > 1 && !s.loading ? "" : "disabled"} aria-label="上一页">${icon("chevron-left")}</button><span>${s.page} / ${totalPages}</span><button class="icon-button" data-action="asmr-next" ${s.page < totalPages && !s.loading ? "" : "disabled"} aria-label="下一页">${icon("chevron-right")}</button></div></div>${cards}
    <p class="asmr-privacy-note">${icon("clock")}浏览、详情、字幕与翻译结果会永久保留，仅手动刷新时更新；启用自动翻译后，字幕文本将发送至在线翻译服务。</p>`;
}

function asmrDetailHtml() {
  const work = s.detail?.work || {};
  const tracks = asmrDetailTracks();
  return `<button class="asmr-back" data-action="asmr-back">${icon("chevron-left")}返回作品列表</button>
    <section class="asmr-detail-hero"><div class="asmr-detail-cover"><div class="asmr-cover-fallback">${icon("headphones")}</div>${asmrCoverUrl(work) ? `<img alt="" data-cover-url="${escapeHtml(asmrCoverUrl(work))}" />` : ""}</div><div class="asmr-detail-copy"><span class="asmr-kicker">ASMR WORK #${escapeHtml(asmrWorkId(work))}</span><h2>${escapeHtml(work.title || work.name || "未命名作品")}</h2><p class="asmr-original-title">${escapeHtml(work.titleEn || work.originalTitle || work.artist || work.author || "")}</p><div class="subject-facts"><span class="fact-chip">${icon("music")}${tracks.length} 条音轨</span>${work.hasSubtitle || work.subtitle ? `<span class="fact-chip">${icon("subtitles")}含字幕</span>` : ""}${work.nsfw ? '<span class="fact-chip">R18</span>' : ""}</div><p class="asmr-description">${escapeHtml(work.summary || work.description || "选择下方音轨开始缓存并播放。音频只保存在应用的数据目录。")}</p></div></section>
    ${s.detailLoading ? `<div class="online-error">${icon("download")}<span>正在缓存并准备音轨，较大的文件可能需要一些时间…</span></div>` : ""}
    ${asmrPlayerHtml()}
    <section class="asmr-track-section"><div class="section-heading"><div><h2>音轨</h2><p>保持作品中的文件夹路径，以区分不同配音与音效版本。</p></div><span class="section-note">${tracks.length} TRACKS</span></div><div class="asmr-track-list">${tracks.length ? tracks.map((track, index) => asmrTrackRow(track, index)).join("") : '<div class="inline-empty">此作品暂无可播放音轨。</div>'}</div></section>`;
}

function asmrTrackRow(track, index) {
  const path = asmrTrackPath(track);
  const bytes = Number(track.size || track.bytes || 0);
  const size = track.sizeMb ? sizeLabel(Number(track.sizeMb)) : bytes ? sizeLabel(bytes / 1048576) : "";
  const active = s.player?.trackPath === path;
  const preparing = s.preparingTrack === index && s.detailLoading;
  return `<button class="asmr-track ${active ? "active" : ""} ${preparing ? "preparing" : ""}" data-action="asmr-play-track" data-index="${index}" ${s.detailLoading ? "disabled" : ""}><span class="asmr-track-number">${String(index + 1).padStart(2, "0")}</span><span class="asmr-track-icon">${icon(preparing ? "refresh" : active ? "music" : "play")}</span><span class="asmr-track-copy"><strong>${escapeHtml(track.title || track.name || path)}</strong><small>${escapeHtml(preparing ? "正在缓存到本地…" : path)}</small></span><span class="asmr-track-meta">${asmrTrackSubtitle(track) ? `${icon("subtitles")}<span>字幕</span>` : ""}${size ? `<span>${escapeHtml(size)}</span>` : ""}</span></button>`;
}

function asmrPlayerHtml() {
  const player = s.player;
  if (!player) return `<section class="asmr-player-empty">${icon("play")}<div><strong>选择一条音轨开始收听</strong><span>首次播放会下载到本地，之后可直接播放缓存。</span></div></section>`;
  const cue = player.activeCue >= 0 ? player.cues[player.activeCue] : null;
  const translated = cue && player.translation?.lines?.[player.activeCue];
  const original = cue?.text || "等待字幕…";
  const translationText = translated?.text || "";
  const showTranslation = s.autoTranslate && player.translation?.done && translationText && translationText !== original;
  return `<section class="asmr-player" aria-label="ASMR 本地播放器"><div class="asmr-player-heading"><div><span class="asmr-kicker">NOW PLAYING</span><h3>${escapeHtml(player.title || player.trackPath)}</h3></div><span class="asmr-cache-badge">${icon(player.cached ? "check" : "download")}${player.cached ? "本地缓存" : "已缓存到本地"}</span></div>
    <div class="asmr-subtitle-stage"><div class="asmr-subtitle-display">${showTranslation ? `<span class="asmr-translated-line">${escapeHtml(translationText)}</span><span class="asmr-original-line">${escapeHtml(original)}</span>` : `<span class="asmr-translated-line">${escapeHtml(original)}</span>`}</div><div class="asmr-player-time"><span id="asmr-current-time">${asmrTime(player.currentTime || 0)}</span><span>/</span><span id="asmr-duration">${asmrTime(player.duration || 0)}</span></div></div>
    <audio id="asmr-audio" controls preload="metadata" src="${escapeHtml(player.url)}"></audio>
    <input id="asmr-seek" class="asmr-seek" type="range" min="0" max="${player.duration || 0}" step="0.1" value="${player.currentTime || 0}" aria-label="播放进度" ${player.duration ? "" : "disabled"} />
    <div class="asmr-player-footer"><label class="asmr-checkbox"><input id="asmr-auto-translate" type="checkbox" ${s.autoTranslate ? "checked" : ""} />自动翻译为简体中文</label><span id="asmr-translation-status" class="asmr-translation-status ${player.translation?.error ? "error" : ""}">${escapeHtml(asmrTranslationStatus(player))}</span></div>
    ${player.cues.length ? `<p class="asmr-privacy-note">${icon("sparkles")}${asmrTranslationStatus(player) === "字幕已是简体中文 · 无需翻译" ? "当前字幕已是简体中文，无需发送到在线翻译服务。" : "自动翻译会将当前音轨的字幕文本发送到 Google 翻译，失败时尝试备用服务；始终保留原文。"}</p>` : ""}
  </section>`;
}

function asmrTime(seconds) {
  const value = Math.max(0, Math.floor(Number(seconds) || 0));
  return `${Math.floor(value / 60)}:${String(value % 60).padStart(2, "0")}`;
}

function asmrHtml() {
  if (s.detailLoading && !s.detail) return `<div class="loading-state"><div class="loading-spinner"></div><span>正在读取 ASMR 作品与音轨…</span></div>`;
  if (s.detail) return asmrDetailHtml();
  return asmrBrowseHtml();
}

function mountAsmrPlayer() {
  const player = s.player;
  const audio = $("#asmr-audio");
  if (!player || !audio) return;
  player.audio = audio;
  const resumeAt = () => {
    if (player.currentTime && Number.isFinite(audio.duration) && player.currentTime < audio.duration) audio.currentTime = player.currentTime;
    if (player.wasPlaying) audio.play().catch(() => toast("音频已就绪，请点击播放按钮继续", "error"));
  };
  if (audio.readyState >= 1) resumeAt();
  else audio.addEventListener("loadedmetadata", resumeAt, { once: true });
  audio.addEventListener("timeupdate", () => updateAsmrPlaybackDom());
  audio.addEventListener("durationchange", () => updateAsmrPlaybackDom());
  audio.addEventListener("play", () => { player.wasPlaying = true; });
  audio.addEventListener("pause", () => { player.wasPlaying = false; });
  audio.addEventListener("error", () => toast("音频加载失败，请返回重新选择音轨", "error"));
  $("#asmr-seek")?.addEventListener("input", (event) => {
    if (Number.isFinite(audio.duration)) audio.currentTime = Number(event.target.value);
  });
  updateAsmrPlaybackDom();
}

function updateAsmrPlaybackDom() {
  const player = s.player;
  const audio = player?.audio;
  if (!audio || !audio.isConnected || ctx.state.view !== "asmr") return;
  player.currentTime = audio.currentTime || 0;
  player.duration = Number.isFinite(audio.duration) ? audio.duration : 0;
  player.activeCue = player.cues.findIndex((cue) => player.currentTime >= cue.start && player.currentTime < cue.end);
  const current = $("#asmr-current-time");
  const duration = $("#asmr-duration");
  const seek = $("#asmr-seek");
  if (current) current.textContent = asmrTime(player.currentTime);
  if (duration) duration.textContent = asmrTime(player.duration);
  if (seek) {
    seek.max = String(player.duration || 0);
    seek.value = String(player.currentTime);
    seek.disabled = !player.duration;
  }
  const cue = player.activeCue >= 0 ? player.cues[player.activeCue] : null;
  const display = $(".asmr-subtitle-display");
  if (!display) return;
  const translated = cue && player.translation?.lines?.[player.activeCue];
  const original = cue?.text || "等待字幕…";
  const showTranslation = s.autoTranslate && player.translation?.done && translated?.text && translated.text !== original;
  const next = showTranslation
    ? `<span class="asmr-translated-line">${escapeHtml(translated.text)}</span><span class="asmr-original-line">${escapeHtml(original)}</span>`
    : `<span class="asmr-translated-line">${escapeHtml(original)}</span>`;
  if (display.dataset.cue !== String(player.activeCue) || display.dataset.translation !== String(showTranslation || "")) {
    display.innerHTML = next;
    display.dataset.cue = String(player.activeCue);
    display.dataset.translation = String(showTranslation || "");
  }
}

async function loadAsmr(page = s.page, keyword = s.keyword, refresh = false) {
  const request = ++s.request;
  s.page = page;
  s.keyword = keyword;
  s.loading = true;
  s.error = null;
  if (ctx.state.view === "asmr") render(false);
  try {
    const result = await invoke("asmr_browse", {
      keyword,
      page,
      pageSize: s.pageSize,
      order: s.order,
      sort: s.sort,
      subtitle: s.subtitleOnly ? 1 : 0,
      refresh,
    });
    if (request !== s.request) return;
    s.items = result.items || [];
    s.total = Number(result.total || 0);
    s.pageSize = Number(result.pageSize || s.pageSize);
    s.loaded = true;
  } catch (error) {
    if (request !== s.request) return;
    s.error = String(error);
  } finally {
    if (request === s.request) {
      s.loading = false;
      if (ctx.state.view === "asmr") render(false);
    }
  }
}

async function loadAsmrAuth() {
  if (s.authLoading) return s.authRequest;
  s.authLoading = true;
  s.authRequest = (async () => {
    try {
      s.auth = await invoke("auth_provider_status", { provider: "asmr" });
      ctx.updateAuthStatus(s.auth);
    } catch (error) {
      s.auth = { provider: "asmr", state: "error", tokenStored: false, user: null, error: String(error), checkedAt: null };
      ctx.updateAuthStatus(s.auth);
    } finally {
      s.authLoading = false;
      s.authRequest = null;
      if (ctx.state.view === "asmr") renderActions();
    }
    return s.auth;
  })();
  return s.authRequest;
}

async function loginAsmr(form) {
  if (s.loginLoading) return;
  const data = new FormData(form);
  const name = String(data.get("name") || "").trim();
  const password = String(data.get("password") || "");
  if (!name || !password) {
    toast("请输入 ASMR 账号和密码", "error");
    return;
  }
  s.loginLoading = true;
  const button = $('button[type="submit"]', form);
  setBusy(button, true);
  try {
    s.auth = await invoke("asmr_login", { name, password });
    form.reset();
    ctx.updateAuthStatus(s.auth);
    ctx.toast(`已登录 ASMR：${asmrUserName(s.auth)}`);
    if (ctx.state.view === "asmr") renderActions();
  } catch (error) {
    s.auth = { ...(s.auth || {}), error: String(error) };
    ctx.renderAccountPanel();
    toast(error, "error");
  } finally {
    s.loginLoading = false;
    const passwordInput = $('input[name="password"]', form);
    if (passwordInput) passwordInput.value = "";
    setBusy(button, false);
  }
}

async function logoutAsmr() {
  try {
    s.auth = await invoke("auth_logout", { provider: "asmr" });
    ctx.updateAuthStatus(s.auth);
    toast("已退出 ASMR，Bangumi 账号与本地音频缓存不受影响");
  } catch (error) { toast(error, "error"); }
}

async function openAsmrWork(id, refresh = false) {
  const workId = String(id ?? "").trim();
  if (!workId || workId.length > 160) return;
  const request = ++s.detailRequest;
  s.detailLoading = true;
  render(false);
  try {
    const detail = await invoke("asmr_detail", { workId, refresh });
    if (request !== s.detailRequest) return;
    s.detail = detail;
  } catch (error) {
    if (request !== s.detailRequest) return;
    toast(error, "error");
  } finally {
    if (request === s.detailRequest) {
      s.detailLoading = false;
      if (ctx.state.view === "asmr") render(false);
    }
  }
}

let asmrPlayRequest = 0;

async function playAsmrTrack(index) {
  const track = asmrDetailTracks()[index];
  if (!track || s.detailLoading) return;
  const work = s.detail?.work || {};
  const request = ++asmrPlayRequest;
  s.preparingTrack = index;
  const previous = s.player;
  if (previous?.audio) {
    previous.currentTime = previous.audio.currentTime || 0;
    previous.audio.pause();
  }
  s.detailLoading = true;
  render(false);
  try {
    const playback = await invoke("asmr_play", { workId: asmrWorkId(work), trackPath: asmrTrackPath(track) });
    if (request !== asmrPlayRequest) return;
    const sameTrack = previous?.trackPath === asmrTrackPath(track);
    s.player = {
      ...playback,
      trackPath: asmrTrackPath(track),
      title: track.title || track.name || asmrTrackPath(track),
      cues: sameTrack ? previous.cues : [],
      translation: sameTrack ? previous.translation : { loading: false, done: false, lines: [], error: null },
      currentTime: sameTrack ? previous.currentTime || 0 : 0,
      duration: sameTrack ? previous.duration || 0 : 0,
      activeCue: -1,
      wasPlaying: sameTrack ? previous.wasPlaying : true,
      audio: null,
    };
    s.detailLoading = false;
    render(false);
    const audio = s.player?.audio;
    if (audio) audio.play().catch(() => toast("音轨已就绪，请点击播放按钮开始", "error"));
    if (s.player?.trackPath && asmrTrackSubtitle(track)) await loadAsmrSubtitle();
  } catch (error) {
    if (request !== asmrPlayRequest) return;
    s.detailLoading = false;
    s.preparingTrack = null;
    toast(error, "error");
    if (ctx.state.view === "asmr") render(false);
  } finally {
    if (request === asmrPlayRequest) {
      s.detailLoading = false;
      s.preparingTrack = null;
    }
  }
}

async function loadAsmrSubtitle(refresh = false) {
  const player = s.player;
  if (!player) return;
  try {
    const subtitle = await invoke("asmr_subtitle", { workId: asmrWorkId(s.detail?.work), trackPath: player.trackPath, refresh });
    if (s.player !== player) return;
    player.cues = subtitle.cues || [];
    if (s.autoTranslate && player.cues.length) await translateAsmrSubtitle(refresh);
    else updateAsmrTranslationStatus();
  } catch (error) {
    if (s.player !== player) return;
    player.translation = { loading: false, done: false, lines: [], error: `字幕加载失败：${error}` };
    updateAsmrTranslationStatus();
  }
}

async function translateAsmrSubtitle(refresh = false) {
  const player = s.player;
  if (!player?.cues.length || player.translation?.loading) return;
  player.translation = { loading: true, done: false, lines: [], error: null };
  updateAsmrTranslationStatus();
  try {
    const result = await invoke("asmr_translate", { texts: player.cues.map((cue) => cue.text), targetLanguage: "zh-CN", refresh });
    if (s.player !== player) return;
    player.translation = { ...result, loading: false, done: true, error: result.lines?.some((line) => line.error) ? "部分字幕翻译失败，已保留对应原文" : null };
    updateAsmrTranslationStatus();
    updateAsmrPlaybackDom();
  } catch (error) {
    if (s.player !== player) return;
    player.translation = { loading: false, done: false, lines: [], error: `翻译失败，已保留原文：${error}` };
    updateAsmrTranslationStatus();
  }
}

function asmrTranslationStatus(player) {
  if (player.translation?.error) return player.translation.error;
  if (player.translation?.loading) return "正在翻译字幕…";
  if (player.translation?.done && player.translation.sourceLanguage === player.translation.targetLanguage) return "字幕已是简体中文 · 无需翻译";
  if (player.translation?.done) return "翻译完成 · 在线服务";
  return player.cues.length ? "字幕已加载" : "此音轨没有匹配字幕";
}

function updateAsmrTranslationStatus() {
  const player = s.player;
  const status = $("#asmr-translation-status");
  if (!player || !status) return;
  status.classList.toggle("error", Boolean(player.translation?.error));
  status.textContent = asmrTranslationStatus(player);
}

function asmrAccountHtml(status) {
  const auth = s.auth?.error ? s.auth : (status || s.auth || {});
  if (auth.state === "connected" && auth.user) {
    return `<div class="account-card"><span class="account-avatar">${icon("check")}</span><span class="account-copy"><strong>${escapeHtml(asmrUserName(auth))}</strong><span>独立 ASMR 账号 · 登录令牌保存在系统凭据管理器</span></span><button class="button small" data-action="asmr-logout">退出 ASMR</button></div><p class="settings-description">退出账号不会删除已下载的音频、字幕或翻译缓存。浏览公开作品通常不需要登录。</p>`;
  }
  return `${auth.error ? `<p class="auth-notice error">${icon("close")}${escapeHtml(auth.error)}</p>` : ""}<div class="auth-notice">${icon("key")}<span class="auth-notice-copy">ASMR 使用独立登录，不会影响 Bangumi 账号。<small>密码只用于本次认证请求，不写入源码、数据库或浏览器存储；仅保存服务端返回的令牌。</small></span></div><form id="asmr-login-form" class="form-stack"><label><span class="form-label">账号</span><input class="text-input" name="name" autocomplete="username" required maxlength="160" /></label><label><span class="form-label">密码</span><input class="text-input" name="password" type="password" autocomplete="current-password" required maxlength="1024" /></label><button class="button primary" type="submit">${icon("key")}登录 ASMR</button></form>${auth.tokenStored ? `<button class="button small danger" data-action="asmr-logout">删除已保存令牌</button>` : ""}`;
}
      function renderActions() {
        const refreshing = s.detail ? s.detailLoading : s.loading;
        return `<button class="button" data-action="reload-asmr" ${refreshing ? "disabled" : ""}>${icon("refresh")}<span>${s.detail ? "刷新作品" : "刷新"}</span></button><button class="button primary" data-action="asmr-account">${icon("user")}<span>${s.auth?.user ? escapeHtml(asmrUserName(s.auth)) : "登录 ASMR"}</span></button>`;
      }

      async function activate() {
        if (!s.auth) await loadAsmrAuth();
        if (!s.detail && !s.loaded && !s.loading) await loadAsmr(1, "");
      }

      function deactivate() {
        if (s.player?.audio) {
          s.player.currentTime = s.player.audio.currentTime || 0;
          s.player.audio.pause();
          s.player.wasPlaying = false;
        }
      }

      async function refreshAsmr() {
        if (s.detail) {
          await openAsmrWork(asmrWorkId(s.detail.work), true);
          if (s.player?.trackPath) await loadAsmrSubtitle(true);
        } else {
          await loadAsmr(s.page, s.keyword, true);
        }
      }

      async function handleAction(action, element) {
        switch (action) {
          case "asmr-account": ctx.openAccountCenter("asmr"); break;
          case "asmr-logout": await logoutAsmr(); break;
          case "reload-asmr": await refreshAsmr(); break;
          case "asmr-prev": if (s.page > 1) await loadAsmr(s.page - 1); break;
          case "asmr-next": if (s.page * s.pageSize < s.total) await loadAsmr(s.page + 1); break;
          case "asmr-open-work": await openAsmrWork(element.dataset.id); break;
          case "asmr-back": s.detail = null; ++s.detailRequest; render(false); break;
          case "asmr-play-track": await playAsmrTrack(Number(element.dataset.index)); break;
          default: return false;
        }
        return true;
      }

      async function handleSubmit(form) {
        if (form.id === "asmr-search-form") {
          await loadAsmr(1, String(new FormData(form).get("keyword") || "").trim());
          return true;
        }
        if (form.id === "asmr-login-form") {
          await loginAsmr(form);
          return true;
        }
        return false;
      }

      async function handleChange(target) {
        if (target.id === "asmr-order" || target.id === "asmr-sort") {
          s.order = $("#asmr-order").value;
          s.sort = $("#asmr-sort").value;
          await loadAsmr(1);
          return true;
        }
        if (target.id === "asmr-subtitle-only") {
          s.subtitleOnly = target.checked;
          await loadAsmr(1);
          return true;
        }
        if (target.id === "asmr-auto-translate") {
          s.autoTranslate = target.checked;
          if (s.autoTranslate && s.player?.cues.length && !s.player.translation?.done) await translateAsmrSubtitle();
          updateAsmrPlaybackDom();
          return true;
        }
        return false;
      }

      return {
        views: ["asmr"], heading: () => ["LISTEN LOCALLY", "ASMR"], renderHtml: asmrHtml, renderActions,
        mount: mountAsmrPlayer, activate, deactivate,
        handleAction, handleSubmit, handleChange,
        auth: {
          id: "asmr",
          label: "ASMR",
          icon: "headphones",
          description: "作品浏览、本地音频播放与字幕翻译",
          capabilities: ["独立账号密码登录", "仅保存访问令牌", "公开内容免登录"],
          refresh: loadAsmrAuth,
          accountHtml: asmrAccountHtml,
        },
        state: s,
        openWork: openAsmrWork,
        playTrack: playAsmrTrack,
        loadSubtitle: loadAsmrSubtitle,
      };
    },
  });
})();
