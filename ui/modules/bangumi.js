(() => {
  window.MoeKooModules.register({
    id: "bangumi",
    views: ["online", "collection"],
    navItems: [
      { view: "collection", label: "我的 Bangumi", icon: "user", shortcut: "3" },
      { view: "online", label: "Bangumi 浏览", icon: "compass", shortcut: "2" },
    ],
    actions: [
      "reload-online", "online-category", "online-prev", "online-next",
      "reload-collection", "collection-category", "collection-filter", "collection-prev", "collection-next",
      "view-calendar", "select-calendar-day", "reload-calendar",
      "bind-item", "cancel-binding", "bind-subject",
      "open-subject", "open-subject-page",
      "open-watch", "play-episode", "watch-prev-episode", "watch-next-episode", "focus-watch-form", "load-watch-demo",
      "open-watch-search", "play-watch-link", "open-watch-url", "delete-watch-link",
      "open-login-page", "toggle-login-qr", "load-login-qr",
      "open-token-page", "bangumi-logout",
    ],
    changes: ["watch-quality"],
    forms: ["online-search-form", "bind-form", "access-token-form", "watch-link-form"],
    modals: ["subject", "watch"],
    create(ctx) {
      const s = {
        auth: null,
        loginQrCode: null,
        loginQrLoading: false,
        loginQrError: null,
        showLoginQr: false,
        loginQrRequest: 0,
        online: {
          keyword: "", type: 2, items: [], total: 0, offset: 0, limit: 30,
          loading: false, loaded: false, request: 0, error: null,
          recentItems: [], recentLoading: false, recentLoaded: false,
          recentRequest: 0, recentType: null, recentError: null,
        },
        collection: {
          subjectType: 2, collectionType: null, items: [], user: null,
          total: 0, offset: 0, limit: 30, loading: false, loaded: false,
          request: 0, error: null,
        },
        calendar: {
          days: [], selectedDay: null, loading: false, loaded: false, open: false, request: 0,
        },
        watch: {
          links: [], selectedLinkId: null, loading: false, loaded: false, error: null, request: 0,
          hls: null, levels: [], currentLevel: -1, networkRetries: 0,
          player: null, resume: new Map(), mediaKey: "", playbackFailed: false,
          episodeId: 0, episodeSort: 0, episode: null, episodes: [], returnModal: null,
        },
      };

      const watchDemo = {
        label: "公开 HLS 测试片源（非本集内容）",
        url: "https://test-streams.mux.dev/x36xhzz/x36xhzz.m3u8",
      };

      const watchPlatforms = [
        { id: "bilibili", label: "哔哩哔哩", mark: "b", note: "正版番剧与投稿" },
        { id: "youku", label: "优酷", mark: "Y", note: "官方版权内容" },
        { id: "iqiyi", label: "爱奇艺", mark: "i", note: "官方版权内容" },
        { id: "tencent", label: "腾讯视频", mark: "V", note: "官方版权内容" },
      ];

      let watchPreferences = { rate: 1, volume: 1, muted: false };
      try {
        const saved = JSON.parse(localStorage.getItem("moe-koo-rs-player") || "null");
        if (saved && [0.5, 0.75, 1, 1.25, 1.5, 2].includes(saved.rate)) watchPreferences.rate = saved.rate;
        if (saved && Number.isFinite(saved.volume)) watchPreferences.volume = Math.max(0, Math.min(1, saved.volume));
        if (saved && typeof saved.muted === "boolean") watchPreferences.muted = saved.muted;
      } catch {}

      function saveWatchPreferences() {
        try { localStorage.setItem("moe-koo-rs-player", JSON.stringify(watchPreferences)); } catch {}
      }

      function authTime(timestamp) {
        if (!timestamp) return "";
        return new Date(timestamp * 1000).toLocaleTimeString("zh-CN", { hour: "2-digit", minute: "2-digit" });
      }

      async function refreshBangumiAuth() {
        s.auth = await ctx.invoke("auth_provider_status", { provider: "bangumi" });
        return s.auth;
      }

      function bangumiAccountHtml(status) {
        const auth = s.auth?.error ? s.auth : (status || s.auth || {});
        if (auth.state === "connected" && auth.user) {
          const user = auth.user;
          const checked = auth.checkedAt ? `最近验证 ${authTime(auth.checkedAt)}` : "令牌已通过验证";
          return `<div class="account-card"><div class="account-avatar">${user.avatar ? `<img alt="" data-cover-url="${escapeHtml(user.avatar)}" />` : icon("user")}</div><div class="account-copy"><strong>${escapeHtml(user.nickname || user.username)}</strong><span>@${escapeHtml(user.username)} · ID ${escapeHtml(user.id)}</span></div><button class="button small" data-action="bangumi-logout">退出登录</button></div><p class="form-hint auth-check-detail">${icon("check")}${checked} · 令牌保存在系统凭据管理器。退出不会更改 Bangumi 账号。</p>`;
        }
        const qrPanel = s.showLoginQr ? `<div class="login-qr-panel"><div class="login-qr-frame">${s.loginQrLoading ? `<div class="loading-spinner"></div>` : s.loginQrCode ? `<img src="${escapeHtml(s.loginQrCode)}" alt="Bangumi 官方登录页二维码" />` : `<span>${escapeHtml(s.loginQrError || "二维码加载失败")}</span>`}</div><div class="login-qr-copy"><strong>用 iPhone 相机扫码</strong><span>扫码后在 Safari 中登录并生成令牌。二维码只打开官方页面，不会自动同步网页登录状态。</span>${s.loginQrError ? `<button class="button small" data-action="load-login-qr">${icon("refresh")}重试</button>` : `<button class="button small" data-action="open-login-page">${icon("external")}在电脑浏览器打开</button>`}</div></div>` : "";
        return `${auth.error ? `<div class="auth-notice error">${icon("close")}<div class="auth-notice-copy"><span>${escapeHtml(auth.error)}</span>${auth.checkedAt ? `<small>最近验证 ${authTime(auth.checkedAt)}</small>` : ""}</div></div>` : ""}
          <div class="auth-login-actions"><button class="button primary" data-action="open-login-page">${icon("user")}使用账号密码登录</button><button class="button" data-action="toggle-login-qr">${icon("qr")}${s.showLoginQr ? "收起二维码" : "iPhone 扫码"}</button><button class="button" data-action="open-token-page">${icon("key")}打开令牌页面</button></div>
          ${qrPanel}
          <p class="form-hint auth-login-hint">账号、密码和验证码只在 Bangumi 官方页面填写。网页登录成功后，仍需生成个人访问令牌并粘贴回客户端。</p>
          <form id="access-token-form" class="token-form"><label class="form-label" for="access-token">个人访问令牌</label><div class="token-input-row"><input class="text-input" id="access-token" name="token" type="password" placeholder="粘贴 Bangumi 个人访问令牌" autocomplete="off" spellcheck="false" required /><button class="button primary" type="submit">验证并登录</button></div><p class="form-hint">令牌通过 <code>/v0/me</code> 验证后保存，不会写入数据库、日志或前端状态。</p></form>
          ${auth.tokenStored ? `<button class="button small danger" data-action="bangumi-logout">删除已保存令牌</button>` : ""}`;
      }

      async function loadLoginQr() {
        const request = ++s.loginQrRequest;
        s.loginQrLoading = true;
        s.loginQrError = null;
        ctx.renderAccountPanel();
        try {
          const dataUrl = await ctx.invoke("login_qr_code");
          if (request !== s.loginQrRequest) return;
          s.loginQrCode = dataUrl;
        } catch (error) {
          if (request !== s.loginQrRequest) return;
          s.loginQrError = String(error);
        } finally {
          if (request === s.loginQrRequest) {
            s.loginQrLoading = false;
            ctx.renderAccountPanel();
          }
        }
      }

      function toggleLoginQr() {
        s.showLoginQr = !s.showLoginQr;
        if (!s.showLoginQr) {
          s.loginQrRequest += 1;
          s.loginQrLoading = false;
        }
        ctx.renderAccountPanel();
        if (s.showLoginQr && !s.loginQrCode && !s.loginQrLoading) void loadLoginQr();
      }

      async function saveAccessToken(form) {
        const input = $('input[name="token"]', form);
        const button = $('button[type="submit"]', form);
        ctx.setBusy(button, true);
        try {
          s.auth = await ctx.invoke("save_access_token", { token: input.value });
          ctx.updateAuthStatus(s.auth);
          ctx.toast(`已登录 Bangumi：${s.auth.user?.nickname || s.auth.user?.username || "账号"}`);
          if (ctx.state.view === "collection") await ctx.navigate("collection");
        } catch (error) {
          s.auth = { ...(s.auth || {}), state: "error", error: String(error) };
          ctx.updateAuthStatus(s.auth);
          ctx.toast(error, "error");
        } finally {
          input.value = "";
          ctx.setBusy(button, false);
        }
      }

      async function logoutBangumi() {
        const button = $('[data-action="bangumi-logout"]');
        ctx.setBusy(button, true);
        try {
          s.auth = await ctx.invoke("auth_logout", { provider: "bangumi" });
          s.collection = { subjectType: 2, collectionType: null, items: [], user: null, total: 0, offset: 0, limit: 30, loading: false, loaded: false, request: s.collection.request + 1, error: null };
          ctx.updateAuthStatus(s.auth);
          ctx.toast("已退出 Bangumi，ASMR 账号不受影响");
          if (ctx.state.view === "collection") await ctx.navigate("collection");
        } catch (error) {
          ctx.toast(error, "error");
        } finally {
          ctx.setBusy(button, false);
        }
      }

      const onlineCategories = [
        { type: 1, key: "book", label: "书籍", english: "BOOKS", icon: "book", description: "从小说到漫画，在文字与分镜之间发现下一本想读的作品。" },
        { type: 2, key: "anime", label: "动画", english: "ANIME", icon: "play", description: "热门动画、季度新作与当周放送，一站式找到下一部想看的作品。" },
        { type: 3, key: "music", label: "音乐", english: "MUSIC", icon: "music", description: "动画歌曲、游戏原声与独立专辑，按 Bangumi 排行探索好音乐。" },
        { type: 4, key: "game", label: "游戏", english: "GAMES", icon: "game", description: "从视觉小说到主机游戏，浏览热门作品与最近更新的条目。" },
        { type: 6, key: "real", label: "三次元", english: "LIVE ACTION", icon: "film", description: "电影、电视剧与综艺，用 Bangumi 公开数据发现真实世界的作品。" },
      ];

      const collectionStatuses = [
        { value: null, label: "全部" },
        { value: 1, label: "想看" },
        { value: 2, label: "看过" },
        { value: 3, label: "在看" },
        { value: 4, label: "搁置" },
        { value: 5, label: "抛弃" },
      ];

      function collectionStatusLabel(type) {
        return collectionStatuses.find((status) => status.value === Number(type))?.label || "未知状态";
      }

      function collectionAccountHtml(auth) {
        const user = s.collection.user || auth?.user;
        const name = user?.nickname || user?.username || "Bangumi 账号";
        return `<section class="collection-account"><div class="collection-account-icon">${user?.avatar ? `<img alt="" data-cover-url="${escapeHtml(user.avatar)}" />` : icon("user")}</div><div class="collection-account-copy"><span class="online-kicker">MY BANGUMI</span><h2>${escapeHtml(name)} 的收藏</h2><p>${user?.username ? `@${escapeHtml(user.username)} · ` : ""}读取 Bangumi 账号中的条目、评分、状态与观看进度。</p></div><div class="collection-account-stat"><strong>${number(s.collection.total)}</strong><span>${onlineCategory(s.collection.subjectType).label}收藏</span></div><button class="button" data-action="reload-collection">${icon("refresh")}同步收藏</button></section>`;
      }

      function collectionHtml() {
        const auth = s.auth || ctx.authStatus("bangumi");
        const connected = auth?.state === "connected" && auth.user;
        const categories = onlineCategories.map((category) => `<button class="category-button category-${category.key} ${s.collection.subjectType === category.type ? "active" : ""}" data-action="collection-category" data-type="${category.type}"><span data-icon="${category.icon}"></span><span>${category.label}<small>${category.english}</small></span></button>`).join("");
        const account = collectionAccountHtml(auth);
        if (!connected) {
          return `${account}<section class="empty-state"><div class="empty-illustration">${icon("user")}</div><h2>登录后查看你的 Bangumi 收藏</h2><p>${escapeHtml(auth?.error || "客户端不会自动导入账号收藏；连接 Bangumi 后会在这里显示你自己的动画、书籍、音乐与游戏记录。")}</p><button class="button primary" data-action="open-account-center" data-provider="bangumi">${icon("key")}登录 Bangumi</button></section>`;
        }
        const filters = collectionStatuses.map((status) => `<button class="filter-pill ${s.collection.collectionType === status.value ? "active" : ""}" data-action="collection-filter" data-type="${status.value ?? ""}">${status.label}${status.value === null ? `<span>${number(s.collection.total)}</span>` : ""}</button>`).join("");
        const canPrev = s.collection.offset > 0;
        const canNext = s.collection.offset + s.collection.limit < s.collection.total;
        const content = s.collection.loading && !s.collection.loaded
          ? skeletonGrid(10)
          : s.collection.items.length
            ? `<section class="collection-grid">${s.collection.items.map(collectionCard).join("")}</section>`
            : `<section class="empty-state"><div class="empty-illustration">${icon("library")}</div><h2>这个筛选下还没有收藏</h2><p>可以切换收藏状态，或到 Bangumi 官网添加作品后重新同步。</p><button class="button" data-action="reload-collection">${icon("refresh")}重新同步</button></section>`;
        return `${account}<section class="online-category-panel" aria-label="我的 Bangumi 分类"><div class="online-category-label"><span>收藏分类</span><small>只读同步</small></div><div class="online-categories">${categories}</div></section>${s.collection.error ? onlineErrorBanner(s.collection.error, "reload-collection") : ""}<section class="home-section"><div class="section-heading"><div><h2>${onlineCategory(s.collection.subjectType).label}收藏</h2><p>${s.collection.collectionType === null ? "全部状态" : collectionStatusLabel(s.collection.collectionType)} · 条目详情会额外读取完整简介与章节</p></div><div class="pagination"><button class="icon-button" data-action="collection-prev" ${canPrev ? "" : "disabled"} aria-label="上一页">${icon("chevron-left")}</button><span>${Math.floor(s.collection.offset / s.collection.limit) + 1} / ${Math.max(1, Math.ceil(s.collection.total / s.collection.limit))}</span><button class="icon-button" data-action="collection-next" ${canNext ? "" : "disabled"} aria-label="下一页">${icon("chevron-right")}</button></div></div><div class="filter-pills collection-filters">${filters}</div>${content}</section>`;
      }

      function collectionCard(entry) {
        const total = entry.subjectType === 1 ? entry.volumes || entry.eps : entry.totalEpisodes || entry.eps;
        const watched = entry.subjectType === 1 ? entry.volumeStatus : entry.episodeStatus;
        const percent = total ? Math.min(100, (watched / total) * 100) : 0;
        const badge = `<span class="poster-badge">${escapeHtml(collectionStatusLabel(entry.collectionType))}${entry.private ? ` · ${icon("key")}` : ""}</span>`;
        const progress = total ? `<div class="poster-progress"><span style="width:${percent}%"></span></div>` : "";
        const rating = entry.myRating ? `<span class="score">${icon("star")}我的 ${entry.myRating}</span><span class="dot"></span>` : entry.score ? `<span class="score">${icon("star")}${entry.score.toFixed(1)}</span><span class="dot"></span>` : "";
        return `<article class="media-card" tabindex="0" role="button" data-action="open-subject" data-id="${entry.bgmId}" aria-label="查看 ${escapeHtml(metaName(entry))}">${posterImage(entry, metaName(entry), `${badge}${progress}`)}<div class="media-info"><div class="media-title" title="${escapeHtml(metaName(entry))}">${escapeHtml(metaName(entry))}</div><div class="media-subtitle">${rating}<span>${total ? `已看 ${watched} / ${total} ${entry.subjectType === 1 ? "卷" : entry.subjectType === 3 ? "条" : "集"}` : escapeHtml(entry.date || "日期未知")}</span></div></div></article>`;
      }

      function onlineCategory(type) {
        return onlineCategories.find((category) => category.type === type) || onlineCategories[1];
      }

      function onlineHtml() {
        const categories = onlineCategories
          .map((category) => `<button class="category-button category-${category.key} ${s.online.type === category.type ? "active" : ""}" data-action="online-category" data-type="${category.type}"><span data-icon="${category.icon}"></span><span>${category.label}<small>${category.english}</small></span></button>`)
          .join("");
        const binding = ctx.state.bindingPath ? bindingBanner() : "";
        const hero = onlineHero(categories);
        if (s.online.keyword) return `${hero}${binding}${onlineSearchHtml()}`;
        if (s.online.loading && !s.online.loaded && !s.online.recentLoaded) {
          return `${hero}${binding}<section class="category-showcase category-${onlineCategory(s.online.type).key} loading-showcase"><div><div class="skeleton-line"></div><div class="skeleton-line"></div><div class="skeleton-line short"></div></div><div class="skeleton-poster"></div></section><div class="section-heading"><div><h2>正在准备分类首页</h2><p>正在读取热门排行与最近更新</p></div></div>${skeletonGrid(10)}`;
        }
        if (!s.online.items.length && !s.online.recentItems.length && (s.online.error || s.online.recentError)) {
          return `${hero}${binding}${onlineErrorBanner(s.online.error || s.online.recentError, "reload-online")}<section class="empty-state"><div class="empty-illustration">${icon("compass")}</div><h2>暂时无法打开${onlineCategory(s.online.type).label}首页</h2><p>请检查网络或代理配置后重试。已经缓存过的数据仍可离线使用。</p><button class="button primary" data-action="reload-online">${icon("refresh")}重新加载</button></section>`;
        }
        return `${hero}${binding}${categoryHomeHtml(onlineCategory(s.online.type))}`;
      }

      function onlineSearchHtml() {
        const cards = s.online.items.length
          ? `<section class="collection-grid">${s.online.items.map(onlineCard).join("")}</section>`
          : `<section class="empty-state"><div class="empty-illustration">${icon("search")}</div><h2>没有找到相关条目</h2><p>换一个关键词，或点击上方分类返回对应首页。</p></section>`;
        const canPrev = s.online.offset > 0;
        const canNext = s.online.offset + s.online.limit < s.online.total;
        return `${s.online.error ? onlineErrorBanner(s.online.error, "reload-online") : ""}
    <div class="section-heading"><div><h2>“${escapeHtml(s.online.keyword)}”的搜索结果</h2><p>共 ${number(s.online.total)} 项 · 使用 Bangumi API，本地缓存减少重复请求</p></div>${onlinePagination(canPrev, canNext)}</div>${cards}`;
      }

      function categoryHomeHtml(category) {
        const featured = s.online.items[0] || s.online.recentItems[0];
        const ranking = s.online.items.slice(0, 10);
        const recent = s.online.recentType === category.type ? s.online.recentItems.slice(0, 10) : [];
        const recentLoading = s.online.recentLoading && s.online.recentType === category.type;
        const canPrev = s.online.offset > 0;
        const canNext = s.online.offset + s.online.limit < s.online.total;
        const rankingContent = ranking.length
          ? `<div class="ranking-strip">${ranking.map((meta, index) => rankCard(meta, index)).join("")}</div>`
          : s.online.loading
            ? skeletonGrid(6)
            : `<div class="inline-empty">热门排行暂时不可用，可以稍后刷新。</div>`;
        const recentContent = recent.length
          ? `<section class="collection-grid">${recent.map(onlineCard).join("")}</section>`
          : recentLoading
            ? skeletonGrid(6)
            : `<div class="inline-empty">${s.online.recentError ? "最近更新加载失败，请稍后重试。" : "暂无最近更新。"}</div>`;
        const calendar = category.type === 2 && s.calendar.open ? calendarBrowseHtml() : "";
        return `${categoryShowcase(category, featured)}
    ${calendar}
    ${s.online.error ? onlineErrorBanner(s.online.error, "reload-online") : ""}
    <section class="home-section">
      <div class="section-heading"><div><h2>${category.label}热门排行</h2><p>Bangumi 综合排名 · 共 ${number(s.online.total)} 项</p></div><span class="section-note">TOP ${ranking.length || "—"}</span></div>
      ${rankingContent}
    </section>
    <section class="home-section">
      <div class="section-heading"><div><h2>最近更新</h2><p>按公开条目日期排序，发现新作与新版本</p></div>${s.online.recentError ? `<button class="button small" data-action="reload-online">${icon("refresh")}重试</button>` : ""}</div>
      ${recentContent}
    </section>
    ${s.online.items.length ? `<section class="home-section">
      <div class="section-heading"><div><h2>浏览全部${category.label}</h2><p>第 ${Math.floor(s.online.offset / s.online.limit) + 1} 页 · 使用本地缓存减少重复请求</p></div>${onlinePagination(canPrev, canNext)}</div>
      <section class="collection-grid">${s.online.items.map(onlineCard).join("")}</section>
    </section>` : ""}`;
      }

      function categoryShowcase(category, featured) {
        const recentCount = s.online.recentType === category.type ? Math.min(s.online.recentItems.length, 10) : 0;
        const featureName = featured ? metaName(featured) : "暂无精选";
        const featureMeta = featured ? `${subjectTypeLabel(featured.subjectType)}${featured.score ? ` · ★ ${featured.score.toFixed(1)}` : ""}` : "加载后显示";
        const featureContent = `<div class="category-feature-art"><div class="category-feature-fallback">${icon(category.icon)}</div>${featured?.image ? `<img class="category-feature-cover" alt="" loading="lazy" data-cover-url="${escapeHtml(featured.image)}" />` : ""}<div class="category-feature-shade"></div><span class="category-feature-badge">${icon("star")}分类精选</span><div class="category-feature-caption"><strong>${escapeHtml(featureName)}</strong><span>${escapeHtml(featureMeta)}</span></div></div>`;
        const feature = featured ? `<article class="category-feature" tabindex="0" role="button" data-action="open-subject" data-id="${featured.bgmId}" aria-label="查看 ${escapeHtml(featureName)}">${featureContent}</article>` : `<div class="category-feature feature-placeholder">${featureContent}</div>`;
        const calendarAction = category.type === 2 ? `<button class="button" data-action="view-calendar" aria-expanded="${s.calendar.open}" aria-controls="bangumi-calendar">${icon("calendar")}${s.calendar.open ? "收起日历" : "放送日历"}</button>` : "";
        return `<section class="category-showcase category-${category.key}">
    <div class="category-showcase-copy"><span class="category-kicker">${category.english} HOME</span><h2>${category.label}首页</h2><p>${category.description}</p><div class="category-stats"><span><strong>${number(s.online.total)}</strong>公开条目</span><span><strong>${number(recentCount)}</strong>最近更新</span></div><div class="category-home-actions">${featured ? `<button class="button primary" data-action="open-subject" data-id="${featured.bgmId}">${icon("play")}查看精选</button>` : ""}${calendarAction}</div></div>
    ${feature}
  </section>`;
      }

      function rankCard(meta, index) {
        return `<article class="rank-card" tabindex="0" role="button" data-action="open-subject" data-id="${meta.bgmId}" aria-label="查看 ${escapeHtml(metaName(meta))}"><span class="rank-number">${String(index + 1).padStart(2, "0")}</span>${posterImage(meta, metaName(meta))}<span class="rank-card-copy"><strong>${escapeHtml(metaName(meta))}</strong><span>${meta.score ? `★ ${meta.score.toFixed(1)}` : "暂无评分"} · ${escapeHtml(meta.date || "日期未知")}</span></span></article>`;
      }

      function onlinePagination(canPrev, canNext) {
        return `<div class="pagination"><button class="icon-button" data-action="online-prev" ${canPrev ? "" : "disabled"} aria-label="上一页">${icon("chevron-left")}</button><span>${Math.floor(s.online.offset / s.online.limit) + 1} / ${Math.max(1, Math.ceil(s.online.total / s.online.limit))}</span><button class="icon-button" data-action="online-next" ${canNext ? "" : "disabled"} aria-label="下一页">${icon("chevron-right")}</button></div>`;
      }

      function onlineHero(categories = "") {
        const category = onlineCategory(s.online.type);
        return `<section class="online-hero bangumi-hero"><div class="online-hero-copy"><span class="online-kicker">BANGUMI · DISCOVER</span><h2>发现下一部喜欢的作品</h2><p>使用 Bangumi 公开条目数据，浏览${category.label}热门与最新作品，或直接搜索标题、匹配本地收藏。</p><form class="online-search-row" id="online-search-form"><label class="search-field">${icon("search")}<input name="keyword" type="search" placeholder="搜索${category.label}、标题或译名…" value="${escapeHtml(s.online.keyword)}" /></label><button class="button primary" type="submit">${icon("search")}搜索</button></form></div><div class="bangumi-source-card"><span class="bangumi-source-icon">${icon("compass")}</span><span class="bangumi-source-copy"><strong>Bangumi 公共目录</strong><span>动画、书籍、音乐、游戏与三次元</span></span><span class="bangumi-source-status"><i></i>公开浏览</span></div></section>${categories ? `<section class="online-category-panel" aria-label="Bangumi 内容分类"><div class="online-category-label"><span>内容分类</span><small>当前 · ${category.label}</small></div><div class="online-categories">${categories}</div></section>` : ""}`;
      }

      function onlineCard(meta) {
        const bind = ctx.state.bindingPath ? `<button class="card-bind-button" data-action="bind-subject" data-id="${meta.bgmId}">绑定到此收藏</button>` : "";
        return `<article class="media-card" tabindex="0" role="button" data-action="open-subject" data-id="${meta.bgmId}" aria-label="查看 ${escapeHtml(metaName(meta))}">
    ${posterImage(meta, metaName(meta), `${bind}<span class="poster-badge">${escapeHtml(subjectTypeLabel(meta.subjectType))}</span>`)}
    <div class="media-info"><div class="media-title" title="${escapeHtml(metaName(meta))}">${escapeHtml(metaName(meta))}</div><div class="media-subtitle">${meta.score ? `<span class="score">${icon("star")}${meta.score.toFixed(1)}</span><span class="dot"></span>` : ""}<span>${escapeHtml(meta.date || "日期未知")}</span></div></div>
  </article>`;
      }

      function subjectTypeLabel(type) {
        return ({ 1: "书籍", 2: "动画", 3: "音乐", 4: "游戏", 6: "三次元" })[type] || "条目";
      }

      function bindingBanner() {
        const item = ctx.state.items.find((entry) => entry.path === ctx.state.bindingPath);
        return `<div class="binding-banner">${icon("link")}<span>正在为 <strong>${escapeHtml(item?.title || "本地收藏")}</strong> 选择 Bangumi 条目，点击封面上的“绑定到此收藏”。</span><button class="button small" data-action="cancel-binding">取消</button></div>`;
      }

      function calendarBrowseHtml() {
        if (!s.calendar.open) return "";
        const loading = s.calendar.loading && !s.calendar.loaded;
        return `<section class="bangumi-calendar-section" id="bangumi-calendar" aria-labelledby="bangumi-calendar-title">
    <div class="bangumi-calendar-heading"><div><span class="calendar-section-kicker">BANGUMI · WEEKLY SCHEDULE</span><h2 id="bangumi-calendar-title">放送日历</h2><p>在浏览动画条目时，直接查看当周每日放送。</p></div><div class="bangumi-calendar-actions"><button class="button" data-action="reload-calendar" ${loading ? "disabled" : ""}>${icon("refresh")}<span>${loading ? "正在更新" : "刷新日历"}</span></button><button class="icon-button" data-action="view-calendar" aria-label="收起放送日历">${icon("close")}</button></div></div>
    ${calendarHtml()}
  </section>`;
      }

      function calendarHtml() {
        if (s.calendar.loading && !s.calendar.loaded) {
          const tabs = Array.from({ length: 7 }, () => '<div class="calendar-day-tab calendar-tab-skeleton"><div class="skeleton-line"></div><div class="skeleton-line short"></div></div>').join("");
          return `<div class="calendar-note">${icon("clock")}正在读取 UTC+8 当周放送表…</div><div class="calendar-day-tabs" aria-hidden="true">${tabs}</div>${skeletonGrid(10)}`;
        }
        const today = new Date().getDay() || 7;
        const selectedDay = s.calendar.days.find((day) => Number(day.weekday.id) === Number(s.calendar.selectedDay)) || s.calendar.days.find((day) => Number(day.weekday.id) === today) || s.calendar.days[0];
        if (!selectedDay) return `<div class="inline-empty">本周暂无放送数据</div>`;
        const tabs = s.calendar.days.map((day) => {
          const weekday = Number(day.weekday.id);
          const isToday = weekday === today;
          const isSelected = weekday === Number(selectedDay.weekday.id);
          const dayName = day.weekday.cn || `星期${weekday}`;
          return `<button class="calendar-day-tab ${isToday ? "today" : ""} ${isSelected ? "active" : ""}" type="button" data-action="select-calendar-day" data-weekday="${weekday}" aria-pressed="${isSelected}" aria-label="${escapeHtml(dayName)}，${day.items.length} 部放送${isToday ? "，今天" : ""}"><span>${escapeHtml(dayName)}</span><span class="calendar-tab-count"><strong>${day.items.length}</strong> 部</span>${isToday ? '<span class="calendar-tab-badge">今天</span>' : ""}</button>`;
        }).join("");
        const items = selectedDay.items.length ? selectedDay.items.map((meta) => `<button class="calendar-show-card" type="button" data-action="open-subject" data-id="${meta.bgmId}" title="${escapeHtml(metaName(meta))}"><span class="calendar-show-poster"><img alt="" loading="lazy" data-cover-url="${escapeHtml(meta.image)}" />${meta.score ? `<span class="calendar-show-score">★ ${meta.score.toFixed(1)}</span>` : ""}</span><span class="calendar-show-copy"><strong>${escapeHtml(metaName(meta))}</strong><span>${escapeHtml(subjectTypeLabel(meta.subjectType))}</span></span></button>`).join("") : `<div class="calendar-panel-empty">${icon("calendar")}<strong>当天暂无放送</strong><span>可以切换其他星期查看。</span></div>`;
        return `<div class="calendar-note">${icon("calendar")}按北京时间（UTC+8）显示一周放送，数据来自 Bangumi 公开日历。</div><nav class="calendar-day-tabs" aria-label="选择放送日期">${tabs}</nav><section class="calendar-day-panel" aria-live="polite"><div class="calendar-panel-heading"><div><p class="calendar-panel-kicker">BANGUMI · DAILY SCHEDULE</p><h2>${escapeHtml(selectedDay.weekday.cn || `星期${selectedDay.weekday.id}`)}<span>· ${selectedDay.items.length} 部放送</span></h2></div><span class="calendar-panel-date">UTC+8</span></div><div class="calendar-show-grid">${items}</div></section>`;
      }

      async function loadOnlineHome(type = s.online.type || 2) {
        s.online.keyword = "";
        s.online.type = type;
        s.online.offset = 0;
        s.online.items = [];
        s.online.total = 0;
        s.online.loaded = false;
        s.online.error = null;
        s.online.recentItems = [];
        s.online.recentLoaded = false;
        s.online.recentType = type;
        s.online.recentError = null;
        await Promise.all([loadOnline("", type, 0), loadOnlineRecent(type)]);
      }

      async function loadOnline(keyword = s.online.keyword, type = s.online.type, offset = 0) {
        const request = ++s.online.request;
        s.online.keyword = keyword;
        s.online.type = type;
        s.online.offset = offset;
        s.online.loading = true;
        s.online.error = null;
        render(false);
        try {
          const page = await invoke("online_search", { keyword, subjectType: type, offset, sort: "rank" });
          if (request !== s.online.request) return;
          s.online.items = page.items;
          s.online.total = page.total;
          s.online.limit = page.limit || 30;
          s.online.offset = page.offset;
          s.online.loaded = true;
        } catch (error) {
          if (request !== s.online.request) return;
          s.online.error = String(error);
          toast(error, "error");
        } finally {
          if (request === s.online.request) {
            s.online.loading = false;
            render(false);
          }
        }
      }

      async function loadOnlineRecent(type) {
        const request = ++s.online.recentRequest;
        s.online.recentType = type;
        s.online.recentLoading = true;
        s.online.recentError = null;
        render(false);
        try {
          const page = await invoke("online_search", { keyword: "", subjectType: type, offset: 0, sort: "date" });
          if (request !== s.online.recentRequest) return;
          s.online.recentItems = page.items;
          s.online.recentLoaded = true;
        } catch (error) {
          if (request !== s.online.recentRequest) return;
          s.online.recentItems = [];
          s.online.recentError = String(error);
        } finally {
          if (request === s.online.recentRequest) {
            s.online.recentLoading = false;
            render(false);
          }
        }
      }

      async function loadCollection(subjectType = s.collection.subjectType, collectionType = s.collection.collectionType, offset = 0) {
        const request = ++s.collection.request;
        s.collection.subjectType = subjectType;
        s.collection.collectionType = collectionType;
        s.collection.offset = offset;
        s.collection.loading = true;
        s.collection.loaded = false;
        s.collection.error = null;
        s.collection.items = [];
        render(false);
        try {
          if (s.auth?.state !== "connected") await refreshBangumiAuth();
          if (s.auth?.state !== "connected") throw new Error(s.auth?.error || "请先登录 Bangumi，再读取你的收藏");
          const page = await invoke("bangumi_collections", {
            subjectType,
            collectionType,
            offset,
            limit: s.collection.limit,
          });
          if (request !== s.collection.request) return;
          s.collection.user = page.user;
          s.collection.items = page.items;
          s.collection.total = page.total;
          s.collection.offset = page.offset;
          s.collection.limit = page.limit || s.collection.limit;
          s.collection.loaded = true;
        } catch (error) {
          if (request !== s.collection.request) return;
          s.collection.error = String(error);
          s.collection.total = 0;
          void refreshBangumiAuth().catch(() => {});
        } finally {
          if (request === s.collection.request) {
            s.collection.loading = false;
            render(false);
          }
        }
      }

      async function loadCalendar() {
        const request = ++s.calendar.request;
        s.calendar.loading = true;
        render(false);
        try {
          const days = await invoke("calendar");
          if (request !== s.calendar.request) return;
          s.calendar.days = days;
          const today = new Date().getDay() || 7;
          const hasSelectedDay = days.some((day) => Number(day.weekday.id) === Number(s.calendar.selectedDay));
          s.calendar.selectedDay = hasSelectedDay ? Number(s.calendar.selectedDay) : Number(days.find((day) => Number(day.weekday.id) === today)?.weekday.id || days[0]?.weekday.id) || null;
          s.calendar.loaded = true;
        } catch (error) {
          if (request !== s.calendar.request) return;
          toast(error, "error");
        } finally {
          if (request === s.calendar.request) {
            s.calendar.loading = false;
            render(false);
          }
        }
      }

      async function openSubject(id) {
        const collected = s.collection.items.find((entry) => entry.bgmId === id) || null;
        openModal("subject", { id, loading: true, detail: null, collection: collected });
        try {
          const detail = await invoke("subject_detail", { id });
          if (ctx.state.modal?.type === "subject" && ctx.state.modal.id === id) {
            if (collected) {
              const index = s.collection.items.findIndex((entry) => entry.bgmId === id);
              if (index >= 0) s.collection.items[index] = { ...collected, ...detail.meta };
            }
            ctx.state.modal = { type: "subject", id, loading: false, detail, collection: collected };
            renderModal();
          }
        } catch (error) {
          if (ctx.state.modal?.type === "subject" && ctx.state.modal.id === id) {
            closeModal();
            toast(error, "error");
          }
        }
      }

      function formatEpisodeSort(sort) {
        return Number.isInteger(sort) ? String(sort) : Number(sort).toFixed(1);
      }

      function episodeActions(episode, title) {
        const action = `data-action="play-episode" data-id="${episode.id}" data-sort="${episode.sort}" data-title="${escapeHtml(title)}"`;
        return `<button class="episode-number" type="button" ${action} aria-label="播放第 ${formatEpisodeSort(episode.sort)} 集">${formatEpisodeSort(episode.sort)}</button><button class="icon-button episode-play-button" type="button" ${action} aria-label="打开第 ${formatEpisodeSort(episode.sort)} 集播放面板">${icon("play")}</button>`;
      }

      function subjectModal() {
        if (ctx.state.modal.loading) {
          return modalFrame("Bangumi 条目", `<div class="loading-state"><div class="loading-spinner"></div><span>正在读取条目与章节信息…</span></div>`, "", true);
        }
        const { meta, episodes, episodeError } = ctx.state.modal.detail;
        const facts = [meta.score ? `★ ${meta.score.toFixed(1)}` : "", meta.rank ? `排名 #${meta.rank}` : "", meta.date || "日期未知", meta.totalEpisodes ? `${meta.totalEpisodes} 集` : meta.volumes ? `${meta.volumes} 卷` : ""].filter(Boolean);
        const watch = meta.subjectType === 2 ? `<button class="button primary" data-action="open-watch" data-id="${meta.bgmId}" data-title="${escapeHtml(metaName(meta))}">${icon("play")}直接看番</button>` : "";
        const bind = ctx.state.bindingPath ? `<button class="button primary" data-action="bind-subject" data-id="${meta.bgmId}">${icon("link")}绑定到此收藏</button>` : "";
        const episodeList = episodes.length
          ? `<div class="online-episode-list">${episodes.map((episode) => {
              const episodeTitle = metaName(meta);
              return `<div class="online-episode">${episodeActions(episode, episodeTitle)}<div class="online-episode-copy"><strong>${escapeHtml(episode.nameCn || episode.name || "未命名")}</strong><span>${escapeHtml(episode.airdate || "放送日期未知")}${episode.duration ? ` · ${escapeHtml(episode.duration)}` : ""}</span></div></div>`;
            }).join("")}</div>`
          : `<p class="form-hint">${escapeHtml(episodeError || "这个条目暂时没有章节信息。")}</p>`;
        const collected = ctx.state.modal.collection;
        const personalTotal = meta.subjectType === 1 ? meta.volumes || meta.eps : meta.totalEpisodes || meta.eps;
        const personalWatched = collected ? (meta.subjectType === 1 ? collected.volumeStatus : collected.episodeStatus) : 0;
        const personalPercent = personalTotal ? Math.min(100, (personalWatched / personalTotal) * 100) : 0;
        const personal = collected ? `<section class="modal-section personal-collection"><div class="detail-section-title"><span>我的 Bangumi</span><span>${escapeHtml(collectionStatusLabel(collected.collectionType))}${collected.private ? " · 私有" : ""}</span></div><div class="personal-collection-facts"><span><small>我的评分</small><strong>${collected.myRating ? `${collected.myRating} / 10` : "未评分"}</strong></span><span><small>观看进度</small><strong>${personalWatched} / ${personalTotal || "—"} ${meta.subjectType === 1 ? "卷" : meta.subjectType === 3 ? "条" : "集"}</strong></span>${collected.updatedAt ? `<span><small>最近更新</small><strong>${escapeHtml(new Date(collected.updatedAt).toLocaleDateString("zh-CN"))}</strong></span>` : ""}</div><div class="progress-track"><span style="width:${personalPercent}%"></span></div>${collected.comment ? `<p class="personal-comment">${escapeHtml(collected.comment)}</p>` : ""}${collected.personalTags?.length ? `<div class="tag-row" style="margin-top:9px">${collected.personalTags.map((tag) => `<span class="tag">${escapeHtml(tag)}</span>`).join("")}</div>` : ""}<p class="form-hint">这里只读展示 Bangumi 账号中的收藏信息，不会修改线上状态。</p></section>` : "";
        return modalFrame("Bangumi 条目", `<div class="subject-modal-hero"><div class="subject-modal-cover">${meta.image ? `<img alt="${escapeHtml(metaName(meta))}" data-cover-url="${escapeHtml(meta.image)}" />` : ""}</div><div class="subject-modal-copy"><div class="detail-kicker">${subjectTypeLabel(meta.subjectType)} · ID ${meta.bgmId}</div><h2>${escapeHtml(metaName(meta))}</h2><p class="subject-original">${escapeHtml(meta.name || "")}</p><div class="subject-facts">${facts.map((fact) => `<span class="fact-chip">${escapeHtml(fact)}</span>`).join("")}</div><div class="tag-row">${(meta.tags || []).slice(0, 10).map((tag) => `<span class="tag">${escapeHtml(tag)}</span>`).join("")}</div><div class="detail-actions">${watch}<button class="button" data-action="open-subject-page" data-id="${meta.bgmId}">${icon("external")}Bangumi 页面</button>${bind}</div></div></div>${personal}<section class="modal-section"><h3>简介</h3><p>${escapeHtml(meta.summary || "这个条目暂时没有简介。")}</p></section><section class="modal-section"><h3>章节与剧集</h3>${episodeList}</section>`, "", false);
      }

      function watchHost(url) {
        try { return new URL(url).host; } catch { return "未知来源"; }
      }

      function watchKindLabel(kind) {
        if (kind === "hls") return "HLS 流媒体";
        return kind === "video" ? "直链视频" : "官方页面";
      }

      function watchLinkEpisodeId(link) {
        return Number(link.episodeId) || 0;
      }

      function scopedWatchLinks() {
        const episodeId = Number(s.watch.episodeId) || 0;
        return s.watch.links.filter((link) => {
          const linkEpisodeId = watchLinkEpisodeId(link);
          return linkEpisodeId === episodeId || linkEpisodeId === 0;
        });
      }

      function preferredWatchLink() {
        const links = scopedWatchLinks();
        const episodeId = Number(s.watch.episodeId) || 0;
        const exact = links.filter((link) => watchLinkEpisodeId(link) === episodeId);
        const general = links.filter((link) => watchLinkEpisodeId(link) === 0);
        return links.find((link) => link.id === s.watch.selectedLinkId)
          || exact.find((link) => link.kind !== "page")
          || exact[0]
          || general.find((link) => link.kind !== "page")
          || general[0]
          || links[0]
          || null;
      }

      function watchEpisodeIndex() {
        return s.watch.episodes.findIndex((episode) => Number(episode.sort) === Number(s.watch.episodeSort));
      }

      function watchEpisodeLabel() {
        if (!s.watch.episodeId) return "通用观看入口";
        const episode = s.watch.episode || s.watch.episodes.find((entry) => Number(entry.id) === Number(s.watch.episodeId));
        const name = episode?.nameCn || episode?.name;
        return `第 ${formatEpisodeSort(s.watch.episodeSort)} 集${name ? ` · ${name}` : ""}`;
      }

      function watchEpisodeNavHtml() {
        if (!s.watch.episodes.length) return "";
        const index = watchEpisodeIndex();
        const previous = index > 0 ? s.watch.episodes[index - 1] : null;
        const next = index >= 0 ? s.watch.episodes[index + 1] : s.watch.episodes[0];
        return `<nav class="watch-episode-nav" aria-label="切换章节"><button class="button small" type="button" data-action="watch-prev-episode" ${previous ? "" : "disabled"}>${icon("chevron-left")}上一集</button><span>${s.watch.episodeId ? `${index >= 0 ? `${index + 1} / ${s.watch.episodes.length}` : "章节"} · ${escapeHtml(watchEpisodeLabel())}` : "通用 · 通用观看入口"}</span><button class="button small" type="button" data-action="watch-next-episode" ${next ? "" : "disabled"}>下一集${icon("chevron-right")}</button></nav>`;
      }

      function watchLinkHtml(link) {
        const selected = link.id === preferredWatchLink()?.id;
        const scope = watchLinkEpisodeId(link) === 0 ? "通用" : `第 ${formatEpisodeSort(link.episodeSort)} 集`;
        return `<article class="watch-link ${selected ? "selected" : ""}"><div class="watch-link-copy"><span class="watch-link-kind">${link.kind === "page" ? icon("external") : icon("play")}${watchKindLabel(link.kind)} · ${scope}</span><strong title="${escapeHtml(link.label)}">${escapeHtml(link.label)}</strong><span>${escapeHtml(watchHost(link.url))}</span></div><div class="watch-link-actions"><button class="button small" data-action="play-watch-link" data-id="${link.id}">${icon("play")}${link.kind === "page" ? "打开" : "播放"}</button><button class="button small" data-action="open-watch-url" data-url="${escapeHtml(link.url)}">${icon("external")}浏览器</button><button class="icon-button" data-action="delete-watch-link" data-id="${link.id}" aria-label="删除 ${escapeHtml(link.label)}">${icon("trash")}</button></div></article>`;
      }

      function watchLevelLabel(level, index) {
        if (level.attrs?.NAME || level.name) return level.attrs?.NAME || level.name;
        if (level.height) return `${level.height}p`;
        if (level.bitrate) return `${Math.round(level.bitrate / 1000)} kbps`;
        return `档位 ${index + 1}`;
      }

      function watchTime(value) {
        const seconds = Math.max(0, Math.floor(Number.isFinite(value) ? value : 0));
        return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
      }

      function watchAdjacentEpisode(direction) {
        const index = watchEpisodeIndex();
        if (index >= 0) return s.watch.episodes[index + direction] || null;
        return direction > 0 ? s.watch.episodes[0] || null : null;
      }

      function watchPlaybackKey() {
        const link = preferredWatchLink();
        return `${ctx.state.modal?.id || 0}:${s.watch.episodeId || 0}:${link?.id || 0}`;
      }

      function createWatchPlayer(video, shell, callbacks) {
        const seek = $("[data-player-seek]", shell);
        const current = $("[data-player-current]", shell);
        const duration = $("[data-player-duration]", shell);
        const rate = $("[data-player-rate]", shell);
        const volume = $("[data-player-volume]", shell);
        const speed = [0.5, 0.75, 1, 1.25, 1.5, 2];
        let destroyed = false;
        let locked = false;
        let idleTimer = null;
        let drag = null;
        let playAttempt = 0;
        let resumeAfterHidden = false;
        let initialPosition = Math.max(0, Number(callbacks.initialPosition) || 0);

        video.volume = watchPreferences.volume;
        video.muted = watchPreferences.muted;
        video.playbackRate = watchPreferences.rate;
        rate.value = String(watchPreferences.rate);
        volume.value = String(watchPreferences.volume);

        function setPhase(phase) {
          if (destroyed) return;
          shell.dataset.phase = phase;
          $$('[data-player-action="toggle"]', shell).forEach((button) => {
            button.innerHTML = icon(phase === "playing" || phase === "loading" ? "pause" : "play");
            button.setAttribute("aria-label", phase === "playing" || phase === "loading" ? "暂停" : "播放");
          });
          if (phase === "paused" || phase === "error") {
            shell.classList.remove("is-idle");
            clearTimeout(idleTimer);
          } else wake();
        }

        function wake() {
          if (destroyed || locked) return;
          shell.classList.remove("is-idle");
          clearTimeout(idleTimer);
          if (!video.paused && !video.ended) idleTimer = setTimeout(() => shell.classList.add("is-idle"), 2800);
        }

        function updateProgress() {
          if (destroyed) return;
          const total = Number.isFinite(video.duration) ? video.duration : 0;
          const position = drag?.target ?? video.currentTime;
          current.textContent = watchTime(position);
          duration.textContent = watchTime(total);
          seek.disabled = !Number.isFinite(total) || total <= 0;
          seek.max = total > 0 ? String(total) : "1";
          seek.value = String(Math.max(0, Math.min(position, total || 0)));
          const played = total > 0 ? Math.max(0, Math.min(1, position / total)) : 0;
          const buffered = total > 0 && video.buffered.length
            ? Math.max(0, Math.min(1, video.buffered.end(video.buffered.length - 1) / total))
            : 0;
          seek.parentElement.style.setProperty("--played", `${played * 100}%`);
          seek.parentElement.style.setProperty("--buffered", `${buffered * 100}%`);
          callbacks.onPosition?.(video.currentTime, total);
        }

        function updateVolume() {
          volume.value = String(video.muted ? 0 : video.volume);
          volume.parentElement.style.setProperty("--filled", `${(video.muted ? 0 : video.volume) * 100}%`);
          $$('[data-player-action="mute"]', shell).forEach((button) => {
            button.innerHTML = icon(video.muted || video.volume === 0 ? "volume-off" : "volume");
            button.setAttribute("aria-label", video.muted ? "取消静音" : "静音");
          });
        }

        function updateNavigation() {
          $$('[data-player-action="previous"]', shell).forEach((button) => { button.disabled = !callbacks.canPrevious(); });
          $$('[data-player-action="next"]', shell).forEach((button) => { button.disabled = !callbacks.canNext(); });
        }

        function updateFullscreen() {
          const active = document.fullscreenElement === shell;
          $$('[data-player-action="fullscreen"]', shell).forEach((button) => {
            button.innerHTML = icon(active ? "fullscreen-exit" : "fullscreen");
            button.setAttribute("aria-label", active ? "退出全屏" : "全屏");
          });
        }

        function play() {
          if (destroyed || video.ended) return;
          const attempt = ++playAttempt;
          wake();
          const result = video.play();
          if (result?.catch) result.catch((error) => {
            if (destroyed || attempt !== playAttempt || error.name === "AbortError") return;
            if (error.name === "NotAllowedError") {
              setPhase("paused");
              callbacks.onStatus?.("自动播放被浏览器拦截，点击播放按钮继续。");
            } else callbacks.onError?.();
          });
        }

        function pause() {
          playAttempt += 1;
          video.pause();
          setPhase("paused");
        }

        function toggle() {
          if (locked) return;
          if (video.ended) seekTo(0);
          if (video.paused) play();
          else pause();
        }

        function seekTo(target) {
          const total = Number.isFinite(video.duration) ? video.duration : 0;
          if (total <= 0 || !Number.isFinite(target)) return;
          const position = Math.max(0, Math.min(total - 0.15, target));
          callbacks.onSeek?.(position);
          video.currentTime = position;
          updateProgress();
          wake();
        }

        function seekTarget(event) {
          const rect = seek.getBoundingClientRect();
          const total = Number.isFinite(video.duration) ? video.duration : 0;
          return rect.width > 0 && total > 0
            ? Math.max(0, Math.min(1, (event.clientX - rect.left) / rect.width)) * total
            : 0;
        }

        function releaseSeek() {
          const pointer = drag;
          drag = null;
          if (pointer && seek.hasPointerCapture(pointer.id)) seek.releasePointerCapture(pointer.id);
          return pointer;
        }

        function setRate(value) {
          if (!speed.includes(value)) return;
          video.playbackRate = value;
          watchPreferences.rate = value;
          rate.value = String(value);
          saveWatchPreferences();
          callbacks.onStatus?.(value === 1 ? "已恢复正常播放速度。" : `播放速度已设为 ${value} 倍。`);
        }

        function setVolume(value) {
          const next = Math.max(0, Math.min(1, Number(value)));
          if (!Number.isFinite(next)) return;
          video.volume = next;
          if (next > 0) video.muted = false;
          watchPreferences.volume = video.volume;
          watchPreferences.muted = video.muted;
          saveWatchPreferences();
          updateVolume();
        }

        function toggleMute() {
          video.muted = !video.muted;
          watchPreferences.muted = video.muted;
          saveWatchPreferences();
          updateVolume();
          wake();
        }

        function toggleLock() {
          locked = !locked;
          shell.classList.toggle("is-locked", locked);
          $("[data-player-unlock]", shell).setAttribute("aria-pressed", String(locked));
          if (locked) {
            clearTimeout(idleTimer);
            shell.classList.remove("is-idle");
          } else wake();
        }

        async function toggleFullscreen() {
          try {
            if (document.fullscreenElement) await document.exitFullscreen();
            else if (shell.requestFullscreen) await shell.requestFullscreen();
            else callbacks.onStatus?.("当前 WebView 不支持全屏。", true);
          } catch {
            callbacks.onStatus?.("无法进入全屏，可尝试浏览器打开。", true);
          }
        }

        async function togglePip() {
          try {
            if (document.pictureInPictureElement) await document.exitPictureInPicture();
            else if (document.pictureInPictureEnabled && video.requestPictureInPicture) await video.requestPictureInPicture();
            else callbacks.onStatus?.("当前 WebView 不支持画中画。", true);
          } catch {
            callbacks.onStatus?.("无法开启画中画，可尝试浏览器打开。", true);
          }
        }

        function runAction(action) {
          if (action === "toggle") toggle();
          else if (action === "previous") callbacks.onPrevious?.();
          else if (action === "next") callbacks.onNext?.();
          else if (action === "mute") toggleMute();
          else if (action === "lock") toggleLock();
          else if (action === "fullscreen") void toggleFullscreen();
          else if (action === "pip") void togglePip();
          else if (action === "retry") callbacks.onRetry?.();
          else return;
          wake();
        }

        function onKeyDown(event) {
          if (destroyed || event.defaultPrevented) return;
          const key = event.key.length === 1 ? event.key.toLowerCase() : event.key;
          if (key === "Escape" && document.fullscreenElement === shell) {
            event.preventDefault();
            event.stopImmediatePropagation();
            void toggleFullscreen();
            return;
          }
          if (locked) {
            if (!event.target.closest?.("[data-player-unlock]") && [" ", "Enter", "ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "Home", "End", "PageUp", "PageDown", "f", "m"].includes(key)) {
              event.preventDefault();
              event.stopImmediatePropagation();
            }
            return;
          }
          if (event.target instanceof Element && event.target.closest("input,textarea,select,button,[contenteditable=true]")) return;
          if (key === " ") { event.preventDefault(); toggle(); }
          else if (key === "ArrowLeft") { event.preventDefault(); seekTo(video.currentTime - 5); }
          else if (key === "ArrowRight") { event.preventDefault(); seekTo(video.currentTime + 5); }
          else if (key === "ArrowUp") { event.preventDefault(); callbacks.onPrevious?.(); }
          else if (key === "ArrowDown") { event.preventDefault(); callbacks.onNext?.(); }
          else if (key === "PageUp") { event.preventDefault(); callbacks.onPrevious?.(); }
          else if (key === "PageDown") { event.preventDefault(); callbacks.onNext?.(); }
          else if (key === "Home") { event.preventDefault(); seekTo(0); }
          else if (key === "End" && Number.isFinite(video.duration)) { event.preventDefault(); seekTo(video.duration); }
          else if (key === "m") toggleMute();
          else if (key === "f") void toggleFullscreen();
          else return;
          wake();
        }

        function onLoadedMetadata() {
          if (destroyed) return;
          video.playbackRate = watchPreferences.rate;
          rate.value = String(watchPreferences.rate);
          if (initialPosition > 0 && Number.isFinite(video.duration) && initialPosition < video.duration - 1) {
            video.currentTime = Math.min(initialPosition, video.duration - 0.15);
          }
          initialPosition = 0;
          updateProgress();
          play();
        }

        function onTimeUpdate() {
          updateProgress();
        }

        function onPlay() { setPhase("playing"); }
        function onPause() { if (!video.ended) setPhase("paused"); }
        function onWaiting() { if (!video.paused) setPhase("loading"); }
        function onPlaying() { setPhase("playing"); }
        function onSeeking() { if (!video.paused) setPhase("loading"); }
        function onSeeked() { setPhase(video.paused ? "paused" : "playing"); }
        function onEnded() {
          setPhase("paused");
          callbacks.onEnded?.();
        }
        function onError() {
          setPhase("error");
          callbacks.onError?.();
        }
        function onVisibilityChange() {
          if (document.hidden) {
            resumeAfterHidden = !video.paused;
            pause();
            callbacks.onVisibility?.(true);
          } else {
            callbacks.onVisibility?.(false);
            if (resumeAfterHidden) play();
            resumeAfterHidden = false;
          }
        }
        function onClick(event) {
          const action = event.target.closest("[data-player-action]");
          if (action && !action.disabled) runAction(action.dataset.playerAction);
          else if (event.target === video) toggle();
          wake();
        }
        function onPointerDown(event) {
          if (event.target !== seek || event.button !== 0 || seek.disabled || drag) return;
          event.preventDefault();
          seek.focus({ preventScroll: true });
          drag = { id: event.pointerId, x: event.clientX, target: seekTarget(event) };
          seek.setPointerCapture(event.pointerId);
          updateProgress();
          wake();
        }
        function onPointerMove(event) {
          wake();
          if (!drag || drag.id !== event.pointerId) return;
          if (Math.abs(event.clientX - drag.x) > 3) drag.x = event.clientX;
          drag.target = seekTarget(event);
          updateProgress();
        }
        function onPointerUp(event) {
          if (!drag || drag.id !== event.pointerId) return;
          const target = seekTarget(event);
          releaseSeek();
          seekTo(target);
        }
        function onPointerCancel() {
          releaseSeek();
          updateProgress();
        }
        function onSeekChange() {
          if (!drag) seekTo(Number(seek.value));
        }

        shell.addEventListener("click", onClick);
        shell.addEventListener("dblclick", (event) => {
          if (event.target === video && !locked) void toggleFullscreen();
        });
        shell.addEventListener("pointerdown", onPointerDown);
        shell.addEventListener("pointermove", onPointerMove);
        shell.addEventListener("pointerup", onPointerUp);
        shell.addEventListener("pointercancel", onPointerCancel);
        shell.addEventListener("focusin", wake);
        seek.addEventListener("change", onSeekChange);
        rate.addEventListener("change", () => setRate(Number(rate.value)));
        volume.addEventListener("input", () => setVolume(Number(volume.value)));
        $("[data-player-unlock]", shell).addEventListener("click", toggleLock);
        video.addEventListener("loadedmetadata", onLoadedMetadata);
        video.addEventListener("durationchange", updateProgress);
        video.addEventListener("timeupdate", onTimeUpdate);
        video.addEventListener("progress", updateProgress);
        video.addEventListener("play", onPlay);
        video.addEventListener("pause", onPause);
        video.addEventListener("waiting", onWaiting);
        video.addEventListener("playing", onPlaying);
        video.addEventListener("seeking", onSeeking);
        video.addEventListener("seeked", onSeeked);
        video.addEventListener("ended", onEnded);
        video.addEventListener("error", onError);
        video.addEventListener("volumechange", updateVolume);
        video.addEventListener("ratechange", () => { rate.value = String(video.playbackRate); });
        document.addEventListener("keydown", onKeyDown, true);
        document.addEventListener("visibilitychange", onVisibilityChange);
        document.addEventListener("fullscreenchange", updateFullscreen);

        updateVolume();
        updateProgress();
        updateNavigation();
        updateFullscreen();
        setPhase("loading");

        return {
          play, pause, toggle, seek: seekTo, setPhase,
          destroy() {
            if (destroyed) return;
            callbacks.onPosition?.(video.currentTime, video.duration);
            destroyed = true;
            clearTimeout(idleTimer);
            releaseSeek();
            saveWatchPreferences();
            shell.removeEventListener("click", onClick);
            shell.removeEventListener("pointerdown", onPointerDown);
            shell.removeEventListener("pointermove", onPointerMove);
            shell.removeEventListener("pointerup", onPointerUp);
            shell.removeEventListener("pointercancel", onPointerCancel);
            shell.removeEventListener("focusin", wake);
            seek.removeEventListener("change", onSeekChange);
            $("[data-player-unlock]", shell).removeEventListener("click", toggleLock);
            video.removeEventListener("loadedmetadata", onLoadedMetadata);
            video.removeEventListener("durationchange", updateProgress);
            video.removeEventListener("timeupdate", onTimeUpdate);
            video.removeEventListener("progress", updateProgress);
            video.removeEventListener("play", onPlay);
            video.removeEventListener("pause", onPause);
            video.removeEventListener("waiting", onWaiting);
            video.removeEventListener("playing", onPlaying);
            video.removeEventListener("seeking", onSeeking);
            video.removeEventListener("seeked", onSeeked);
            video.removeEventListener("ended", onEnded);
            video.removeEventListener("error", onError);
            video.removeEventListener("volumechange", updateVolume);
            document.removeEventListener("keydown", onKeyDown, true);
            document.removeEventListener("visibilitychange", onVisibilityChange);
            document.removeEventListener("fullscreenchange", updateFullscreen);
            video.pause();
          },
        };
      }

      function setWatchPlayerStatus(message, error = false) {
        const status = $("#watch-player-status");
        if (!status) return;
        status.textContent = message;
        status.classList.toggle("error", error);
      }

      function showWatchQuality() {
        const slot = $("#watch-quality-slot");
        if (!slot || !s.watch.levels.length) return;
        const options = s.watch.levels.map((level, index) => `<option value="${index}">${escapeHtml(watchLevelLabel(level, index))}</option>`).join("");
        slot.innerHTML = `<label class="watch-quality" for="watch-quality">画质<select class="text-input" id="watch-quality"><option value="-1">自动</option>${options}</select></label>`;
        const select = $("#watch-quality");
        if (select) select.value = String(s.watch.currentLevel);
      }

      function stopWatchHls() {
        s.watch.player?.destroy();
        s.watch.player = null;
        s.watch.hls?.destroy();
        s.watch.hls = null;
        s.watch.levels = [];
        s.watch.currentLevel = -1;
        s.watch.networkRetries = 0;
        const video = $("#watch-player");
        const qualitySlot = $("#watch-quality-slot");
        if (qualitySlot) qualitySlot.innerHTML = "";
        if (video) {
          video.pause();
          video.removeAttribute("src");
          video.load();
        }
      }

      function failWatchPlayback() {
        if (s.watch.playbackFailed) return;
        s.watch.playbackFailed = true;
        setWatchPlayerStatus("视频无法播放，可能是格式、防盗链或链接已过期；可以尝试用浏览器打开。", true);
        s.watch.player?.setPhase("error");
      }

      function mountWatchPlayer() {
        if (ctx.state.modal?.type !== "watch") return;
        const selected = preferredWatchLink();
        const video = $("#watch-player");
        const shell = $("[data-watch-player]");
        if (!selected || !video || !shell || selected.kind === "page") return;
        const key = watchPlaybackKey();
        const initialPosition = Number(s.watch.resume.get(key)) || 0;
        s.watch.mediaKey = key;
        s.watch.playbackFailed = false;
        s.watch.player = createWatchPlayer(video, shell, {
          initialPosition,
          canPrevious: () => !!watchAdjacentEpisode(-1),
          canNext: () => !!watchAdjacentEpisode(1),
          onPrevious: () => stepWatchEpisode(-1),
          onNext: () => stepWatchEpisode(1),
          onEnded: () => {
            if (watchAdjacentEpisode(1)) stepWatchEpisode(1);
            else setWatchPlayerStatus("播放结束。可切换上一集或添加其他观看入口。");
          },
          onSeek: (position) => s.watch.hls?.startLoad(position),
          onPosition: (position, total) => {
            if (s.watch.mediaKey !== key || !Number.isFinite(position) || position <= 0) return;
            if (!Number.isFinite(total) || total <= 0 || position < total - 1) s.watch.resume.set(key, position);
          },
          onVisibility: (hidden) => {
            if (hidden) s.watch.hls?.stopLoad();
            else if (s.watch.hls) s.watch.hls.startLoad(video.currentTime);
          },
          onStatus: setWatchPlayerStatus,
          onError: failWatchPlayback,
          onRetry: () => renderModal(),
        });
        if (selected.kind !== "hls") {
          video.src = selected.url;
          setWatchPlayerStatus("若无法播放，可能是格式、防盗链或链接已过期。");
          return;
        }
        if (window.Hls?.isSupported()) {
          const hls = new Hls({
            enableWorker: true,
            workerPath: new URL("vendor/hls.worker.js", document.baseURI).href,
            autoStartLoad: true,
            startPosition: initialPosition,
            backBufferLength: 30,
            xhrSetup(xhr, url) {
              try {
                const target = new URL(url, document.baseURI);
                if (target.protocol !== "https:" || target.username || target.password) throw new Error("unsafe stream URL");
              } catch {
                xhr.abort();
                setWatchPlayerStatus("播放列表包含了不安全的非 HTTPS 地址，已停止加载。", true);
              }
            },
          });
          s.watch.hls = hls;
          s.watch.networkRetries = 0;
          hls.attachMedia(video);
          hls.on(Hls.Events.MANIFEST_PARSED, (_, data) => {
            s.watch.levels = data.levels;
            s.watch.currentLevel = -1;
            hls.currentLevel = -1;
            showWatchQuality();
            setWatchPlayerStatus(`已解析 ${data.levels.length} 档画质，默认自动选择。`);
          });
          hls.on(Hls.Events.LEVEL_SWITCHED, (_, data) => {
            const level = hls.levels[data.level];
            if (level) setWatchPlayerStatus(`正在播放 · ${watchLevelLabel(level, data.level)}${s.watch.currentLevel === -1 ? " · 自动" : ""}`);
          });
          hls.on(Hls.Events.ERROR, (_, data) => {
            if (!data.fatal) return;
            if (data.type === Hls.ErrorTypes.NETWORK_ERROR && data.details === Hls.ErrorDetails.FRAG_LOAD_ERROR && s.watch.networkRetries < 2) {
              s.watch.networkRetries += 1;
              setWatchPlayerStatus(`网络读取失败，正在重试（${s.watch.networkRetries}/2）…`);
              hls.startLoad(video.currentTime);
              return;
            }
            if (data.type === Hls.ErrorTypes.MEDIA_ERROR) {
              setWatchPlayerStatus("媒体解码异常，正在恢复播放…");
              hls.recoverMediaError();
              return;
            }
            failWatchPlayback();
            s.watch.hls?.destroy();
            s.watch.hls = null;
            s.watch.levels = [];
            s.watch.currentLevel = -1;
            const qualitySlot = $("#watch-quality-slot");
            if (qualitySlot) qualitySlot.innerHTML = "";
          });
          hls.loadSource(selected.url);
          setWatchPlayerStatus("正在解析 HLS 主播放列表…");
          return;
        }
        if (video.canPlayType("application/vnd.apple.mpegurl") || video.canPlayType("application/x-mpegURL")) {
          video.src = selected.url;
          setWatchPlayerStatus("正在使用系统 HLS 播放器加载…");
          return;
        }
        setWatchPlayerStatus("当前 WebView 不支持 HLS 播放，可尝试在浏览器打开。", true);
      }

      function watchPlayerHtml() {
        return `<div class="watch-player" data-watch-player data-phase="loading">
          <video id="watch-player" playsinline preload="metadata" aria-label="视频播放器"></video>
          <div class="watch-player-shade" aria-hidden="true"></div>
          <div class="watch-player-loading" role="status"><span class="loading-spinner"></span><span>正在加载视频…</span></div>
          <div class="watch-player-error" role="alert"><span>视频暂时无法加载</span><button type="button" data-player-action="retry">重新加载</button></div>
          <button class="watch-player-big-play" type="button" data-player-action="toggle" aria-label="播放">${icon("play")}</button>
          <div class="watch-player-controls" data-player-controls>
            <div class="watch-player-seek-row"><span data-player-current>0:00</span><div class="watch-player-seek"><input data-player-seek type="range" min="0" max="1" step="0.01" value="0" aria-label="播放进度" /></div><span data-player-duration>0:00</span></div>
            <div class="watch-player-button-row">
              <button class="watch-player-button" type="button" data-player-action="previous" aria-label="上一集" title="上一集（↑ / PageUp）">${icon("chevron-left")}</button>
              <button class="watch-player-button primary" type="button" data-player-action="toggle" aria-label="播放" title="播放 / 暂停（空格）">${icon("play")}</button>
              <button class="watch-player-button" type="button" data-player-action="next" aria-label="下一集" title="下一集（↓ / PageDown）">${icon("chevron-right")}</button>
              <span class="watch-player-spacer"></span>
              <label class="watch-player-rate" title="播放速度"><span class="sr-only">播放速度</span><select data-player-rate aria-label="播放速度"><option value="0.5">0.5×</option><option value="0.75">0.75×</option><option value="1">1.0×</option><option value="1.25">1.25×</option><option value="1.5">1.5×</option><option value="2">2.0×</option></select></label>
              <button class="watch-player-button" type="button" data-player-action="mute" aria-label="静音" title="静音（M）">${icon("volume")}</button>
              <div class="watch-player-volume"><input data-player-volume type="range" min="0" max="1" step="0.01" value="1" aria-label="音量" /></div>
              <button class="watch-player-button" type="button" data-player-action="pip" aria-label="画中画" title="画中画">${icon("pip")}</button>
              <button class="watch-player-button" type="button" data-player-action="lock" aria-label="锁定播放控制" title="锁定播放控制">${icon("lock")}</button>
              <button class="watch-player-button" type="button" data-player-action="fullscreen" aria-label="全屏" title="全屏（F）">${icon("fullscreen")}</button>
            </div>
          </div>
          <button class="watch-player-unlock" type="button" data-player-unlock aria-label="解锁播放控制" title="解锁播放控制" aria-pressed="false">${icon("unlock")}</button>
        </div>`;
      }

      function watchModal() {
        const { id, title } = ctx.state.modal;
        const links = scopedWatchLinks();
        const selected = preferredWatchLink();
        const episodeHeading = s.watch.episodeId ? `第 ${formatEpisodeSort(s.watch.episodeSort)} 集` : "通用入口";
        const platforms = watchPlatforms.map((platform) => `<button class="watch-platform" type="button" data-action="open-watch-search" data-provider="${platform.id}"><span class="watch-platform-mark platform-${platform.id}">${platform.mark}</span><span><strong>${platform.label}</strong><small>${platform.note}</small></span>${icon("external")}</button>`).join("");
        const player = selected && selected.kind !== "page"
          ? `<section class="watch-player-section"><div class="watch-section-heading"><div><span class="watch-section-kicker">${selected.kind === "hls" ? "HLS STREAM" : "DIRECT VIDEO"}</span><h3>${escapeHtml(selected.label)}</h3></div><button class="button small" data-action="open-watch-url" data-url="${escapeHtml(selected.url)}">${icon("external")}浏览器打开</button></div>${watchPlayerHtml()}<p id="watch-player-status" class="form-hint">正在准备播放器…</p><div id="watch-quality-slot"></div></section>`
          : selected
            ? `<section class="watch-player-section"><div class="watch-section-heading"><div><span class="watch-section-kicker">OFFICIAL PAGE</span><h3>${escapeHtml(selected.label)}</h3></div><button class="button primary small" data-action="open-watch-url" data-url="${escapeHtml(selected.url)}">${icon("external")}在浏览器打开</button></div><p class="form-hint">页面类链接会在系统浏览器打开，版权、登录与播放权限由平台决定。</p></section>`
            : "";
        const linksHtml = links.length
          ? `<section class="watch-section"><div class="watch-section-heading"><div><span class="watch-section-kicker">YOUR LINKS</span><h3>${s.watch.episodeId ? "本集与通用入口" : "通用观看入口"}</h3></div><span class="watch-count">${links.length} 个</span></div><div class="watch-link-list">${links.map(watchLinkHtml).join("")}</div></section>`
          : `<div class="watch-empty">${icon("link")}<div><strong>${s.watch.episodeId ? "这一集还没有保存来源" : "还没有保存观看入口"}</strong><span>优先使用本集来源，没有时可回退到通用入口；也可以加载公开测试片源验证播放器。</span><div class="watch-empty-actions"><button class="button primary small" type="button" data-action="load-watch-demo">${icon("play")}测试播放器</button><button class="button small" type="button" data-action="focus-watch-form">${icon("plus")}添加来源</button></div></div></div>`;
        const scopeHint = s.watch.episodeId
          ? `保存后仅对「${escapeHtml(watchEpisodeLabel())}」生效，不影响其他集数。`
          : "保存为通用入口后，没有本集专属来源的章节也可以使用。";
        return `<div class="watch-drawer-backdrop" data-action="backdrop"><aside class="watch-drawer" role="dialog" aria-modal="true" aria-labelledby="watch-drawer-title"><header class="watch-drawer-header"><div><span class="watch-section-kicker">NOW WATCHING · ${escapeHtml(title)}</span><h2 id="watch-drawer-title">${escapeHtml(title)} · ${episodeHeading}</h2><p>${escapeHtml(watchEpisodeLabel())}</p></div><button class="icon-button" type="button" data-action="close-modal" aria-label="关闭播放面板">${icon("close")}</button></header><div class="watch-drawer-body">${watchEpisodeNavHtml()}${s.watch.error ? `<div class="online-error">${icon("close")}<span>${escapeHtml(s.watch.error)}</span></div>` : ""}${s.watch.loading && !s.watch.loaded ? `<div class="loading-state"><div class="loading-spinner"></div><span>正在读取已保存的观看入口…</span></div>` : `${player}${linksHtml}`}<details class="watch-options" ${links.length ? "" : "open"}><summary>正版平台搜索<span>在系统浏览器打开</span></summary><div class="watch-platforms">${platforms}</div></details><details class="watch-source-details" id="watch-source-details" ${links.length ? "" : "open"}><summary>${s.watch.episodeId ? "为这一集添加来源" : "添加通用观看入口"}<span>仅保存你有权使用的 HTTPS 地址</span></summary><form id="watch-link-form" data-subject-id="${id}" data-episode-id="${s.watch.episodeId}" data-episode-sort="${s.watch.episodeSort}"><div class="watch-form-grid"><label class="form-label" for="watch-link-label">名称<input class="text-input" id="watch-link-label" name="label" maxlength="120" placeholder="${s.watch.episodeId ? `例如：第 ${formatEpisodeSort(s.watch.episodeSort)} 集来源` : "例如：通用来源 / 官方页面"}" required /></label><label class="form-label" for="watch-link-kind">类型<select class="text-input" id="watch-link-kind" name="kind"><option value="video">HTTPS 直链视频</option><option value="hls">HLS 流媒体（m3u8）</option><option value="page">官方页面</option></select></label></div><label class="form-label" for="watch-link-url">链接<input class="text-input" id="watch-link-url" name="url" type="url" maxlength="4096" placeholder="https://…" required /></label><p class="form-hint">${scopeHint}</p><div class="watch-form-footer"><p class="form-hint">支持 MP4 / WebM / Ogg 直链和 HLS 主/媒体播放列表；HLS 需允许浏览器跨域读取（CORS）。不绕过登录、DRM 或防盗链，签名链接可能过期。</p><button class="button primary" type="submit">${icon("plus")}保存入口</button></div></form></details><p class="form-hint watch-disclaimer">客户端不内置影视来源，不主动抓取页面；公开测试片源仅用于验证播放器，不代表本集内容。</p></div></aside></div>`;
      }

      async function openWatch(id, title, options = {}) {
        stopWatchHls();
        const returnModal = ctx.state.modal?.type === "subject" ? ctx.state.modal : null;
        const sourceEpisodes = options.episodes || ctx.state.modal?.detail?.episodes || [];
        const episodesBySort = new Map();
        for (const entry of sourceEpisodes) {
          const sort = Number(entry.sort);
          if (!episodesBySort.has(sort)) episodesBySort.set(sort, entry);
        }
        const episodes = [...episodesBySort.values()];
        const episodeId = Number(options.episodeId) || 0;
        const requestedSort = Number(options.episodeSort);
        const episodeSort = Number.isFinite(requestedSort) && requestedSort >= 0 ? requestedSort : 0;
        const episode = options.episode || episodes.find((entry) => Number(entry.id) === episodeId) || null;
        s.watch = {
          links: [], selectedLinkId: null, loading: true, loaded: false, error: null,
          request: s.watch.request + 1, hls: null, levels: [], currentLevel: -1, networkRetries: 0,
          player: null, resume: new Map(), mediaKey: "", playbackFailed: false,
          episodeId, episodeSort, episode, episodes, returnModal,
        };
        openModal("watch", { id, title });
        await loadWatchLinks(id);
      }

      async function openEpisode(element) {
        if (ctx.state.modal?.type !== "subject") return;
        const { meta, episodes } = ctx.state.modal.detail;
        const episodeId = Number(element.dataset.id);
        const episodeSort = Number(element.dataset.sort);
        const episode = episodes.find((entry) => Number(entry.id) === episodeId);
        if (!episode || !Number.isSafeInteger(episodeId) || episodeId <= 0 || !Number.isFinite(episodeSort)) return;
        await openWatch(meta.bgmId, metaName(meta), { episodeId, episodeSort, episode, episodes });
      }

      function selectWatchEpisode(episode) {
        if (!episode) return;
        s.watch.episodeId = Number(episode.id);
        s.watch.episodeSort = Number(episode.sort);
        s.watch.episode = episode;
        s.watch.selectedLinkId = null;
        renderModal();
      }

      function stepWatchEpisode(direction) {
        const index = watchEpisodeIndex();
        const target = index >= 0 ? s.watch.episodes[index + direction] : direction > 0 ? s.watch.episodes[0] : null;
        if (target) selectWatchEpisode(target);
      }

      function focusWatchForm() {
        const details = $("#watch-source-details");
        if (!details) return;
        details.open = true;
        requestAnimationFrame(() => {
          $("#watch-link-url", details)?.focus();
          details.scrollIntoView({ behavior: "smooth", block: "nearest" });
        });
      }

      function closeWatchModal() {
        if (ctx.state.modal?.type !== "watch") return null;
        stopWatchHls();
        s.watch.request += 1;
        const returnModal = s.watch.returnModal;
        s.watch.returnModal = null;
        return returnModal;
      }

      async function loadWatchLinks(id) {
        const request = ++s.watch.request;
        s.watch.loading = true;
        s.watch.error = null;
        renderModal();
        try {
          const links = await ctx.invoke("watch_links", { subjectId: id });
          if (request !== s.watch.request) return;
          s.watch.links = links;
          s.watch.selectedLinkId = preferredWatchLink()?.id || null;
          s.watch.loaded = true;
        } catch (error) {
          if (request !== s.watch.request) return;
          s.watch.error = String(error);
        } finally {
          if (request === s.watch.request) {
            s.watch.loading = false;
            renderModal();
          }
        }
      }

      async function loadWatchDemo() {
        const subjectId = Number(ctx.state.modal?.id);
        if (ctx.state.modal?.type !== "watch" || !subjectId) return;
        const button = $('[data-action="load-watch-demo"]');
        if (button) ctx.setBusy(button, true);
        try {
          const saved = await ctx.invoke("save_watch_link", {
            subjectId,
            episodeId: Number(s.watch.episodeId) || 0,
            episodeSort: Number(s.watch.episodeSort) || 0,
            label: watchDemo.label,
            url: watchDemo.url,
            kind: "hls",
          });
          s.watch.selectedLinkId = saved.id;
          await loadWatchLinks(subjectId);
          ctx.toast("已加载公开测试片源（非本集内容）");
        } catch (error) {
          ctx.toast(error, "error");
        } finally {
          if (button) ctx.setBusy(button, false);
        }
      }

      async function saveWatchLink(form) {
        const id = Number(form.dataset.subjectId);
        const button = $('button[type="submit"]', form);
        const data = new FormData(form);
        ctx.setBusy(button, true);
        try {
          const saved = await ctx.invoke("save_watch_link", {
            subjectId: id,
            episodeId: Number(form.dataset.episodeId) || 0,
            episodeSort: Number(form.dataset.episodeSort) || 0,
            label: String(data.get("label") || "").trim(),
            url: String(data.get("url") || "").trim(),
            kind: String(data.get("kind") || "video"),
          });
          form.reset();
          s.watch.episodeId = Number(saved.episodeId) || 0;
          s.watch.episodeSort = Number(saved.episodeSort) || 0;
          s.watch.selectedLinkId = saved.id;
          await loadWatchLinks(id);
          ctx.toast("观看入口已保存到本机");
        } catch (error) {
          ctx.toast(error, "error");
        } finally {
          ctx.setBusy(button, false);
        }
      }

      async function deleteWatchLink(id) {
        const subjectId = Number(ctx.state.modal?.id);
        try {
          await ctx.invoke("delete_watch_link", { subjectId, id });
          s.watch.links = s.watch.links.filter((link) => link.id !== id);
          s.watch.selectedLinkId = preferredWatchLink()?.id || null;
          renderModal();
          ctx.toast("观看入口已删除");
        } catch (error) {
          ctx.toast(error, "error");
        }
      }

      async function openWatchUrl(url) {
        try { await ctx.invoke("open_watch_url", { url }); } catch (error) { ctx.toast(error, "error"); }
      }

      async function openWatchSearch(provider) {
        const title = String(ctx.state.modal?.title || "").trim();
        const episodeSort = Number(s.watch.episodeSort) || 0;
        const query = s.watch.episodeId ? `${title} 第${formatEpisodeSort(episodeSort)}集` : title;
        try { await ctx.invoke("open_watch_search", { provider, query }); } catch (error) { ctx.toast(error, "error"); }
      }

      async function bindSubject(id) {
        if (!ctx.state.bindingPath) return;
        const path = ctx.state.bindingPath;
        try {
          const updated = await invoke("match_local", { path, subjectId: id });
          updateItem(updated);
          ctx.state.bindingPath = null;
          closeModal();
          ctx.state.view = "library";
          renderShell();
          render(false);
          toast(`已将「${updated.title}」匹配到 ${metaName(updated.meta)}`);
        } catch (error) {
          toast(error, "error");
        }
      }

      function heading(view) {
        if (view === "collection") return ["MY BANGUMI", "我的 Bangumi"];
        if (view === "online") return [s.online.keyword ? "BANGUMI SEARCH" : "BANGUMI EXPLORE", s.online.keyword ? "在线搜索" : "Bangumi 浏览"];
        return ["MOEKOO RS", view];
      }

      function renderHtml(view) {
        if (view === "collection") return collectionHtml();
        return view === "online" ? onlineHtml() : "";
      }

      function renderActions(view) {
        if (view === "collection") return `<button class="button" data-action="reload-collection">${icon("refresh")}<span>同步收藏</span></button>`;
        if (view === "online") {
          return `<button class="button" data-action="reload-online">${icon("refresh")}<span>${s.online.keyword ? "刷新结果" : "刷新首页"}</span></button>`;
        }
        return "";
      }

      async function activate(view) {
        if (view === "collection" && !s.collection.loaded) await loadCollection();
        if (view === "online" && !s.online.loaded) await loadOnlineHome();
      }

      async function handleAction(action, element) {
        switch (action) {
          case "reload-collection": await loadCollection(s.collection.subjectType, s.collection.collectionType, s.collection.offset); break;
          case "collection-category": await loadCollection(Number(element.dataset.type), s.collection.collectionType, 0); break;
          case "collection-filter": await loadCollection(s.collection.subjectType, element.dataset.type === "" ? null : Number(element.dataset.type), 0); break;
          case "collection-prev":
            if (s.collection.offset > 0) await loadCollection(s.collection.subjectType, s.collection.collectionType, Math.max(0, s.collection.offset - s.collection.limit));
            break;
          case "collection-next":
            if (s.collection.offset + s.collection.limit < s.collection.total) await loadCollection(s.collection.subjectType, s.collection.collectionType, s.collection.offset + s.collection.limit);
            break;
          case "reload-online":
            if (s.online.keyword) await loadOnline(s.online.keyword, s.online.type, s.online.offset);
            else await loadOnlineHome(s.online.type);
            break;
          case "online-category": await loadOnlineHome(Number(element.dataset.type)); break;
          case "online-prev":
            if (s.online.offset > 0) await loadOnline(s.online.keyword, s.online.type, Math.max(0, s.online.offset - s.online.limit));
            break;
          case "online-next":
            if (s.online.offset + s.online.limit < s.online.total) await loadOnline(s.online.keyword, s.online.type, s.online.offset + s.online.limit);
            break;
          case "view-calendar":
            s.calendar.open = !s.calendar.open;
            render(false);
            if (!s.calendar.open) break;
            if (!s.calendar.loaded) await loadCalendar();
            requestAnimationFrame(() => $("#bangumi-calendar")?.scrollIntoView({ behavior: "smooth", block: "start" }));
            break;
          case "select-calendar-day":
            s.calendar.selectedDay = Number(element.dataset.weekday);
            render(false);
            break;
          case "reload-calendar": await loadCalendar(); break;
          case "bind-item": {
            const item = ctx.state.items.find((entry) => entry.path === element.dataset.path);
            if (!item) break;
            ctx.state.bindingPath = item.path;
            ctx.state.selectedPath = item.path;
            ctx.state.view = "online";
            renderShell();
            await loadOnline(item.title, null, 0);
            break;
          }
          case "cancel-binding":
            ctx.state.bindingPath = null;
            render();
            break;
          case "bind-subject": await bindSubject(Number(element.dataset.id)); break;
          case "open-subject": await openSubject(Number(element.dataset.id)); break;
          case "open-watch": await openWatch(Number(element.dataset.id), element.dataset.title || metaName(ctx.state.modal?.detail?.meta)); break;
          case "play-episode": await openEpisode(element); break;
          case "watch-prev-episode": stepWatchEpisode(-1); break;
          case "watch-next-episode": stepWatchEpisode(1); break;
          case "focus-watch-form": focusWatchForm(); break;
          case "load-watch-demo": await loadWatchDemo(); break;
          case "open-watch-search": await openWatchSearch(element.dataset.provider); break;
          case "play-watch-link": {
            const link = s.watch.links.find((entry) => entry.id === Number(element.dataset.id));
            if (!link) break;
            s.watch.selectedLinkId = link.id;
            if (link.kind === "page") await openWatchUrl(link.url);
            else renderModal();
            break;
          }
          case "open-watch-url": await openWatchUrl(element.dataset.url); break;
          case "delete-watch-link": await deleteWatchLink(Number(element.dataset.id)); break;
          case "open-subject-page":
            try { await invoke("open_subject", { id: Number(element.dataset.id) }); } catch (error) { toast(error, "error"); }
            break;
          case "open-login-page":
            try { await ctx.invoke("open_login_page"); } catch (error) { ctx.toast(error, "error"); }
            break;
          case "toggle-login-qr": toggleLoginQr(); break;
          case "load-login-qr": await loadLoginQr(); break;
          case "open-token-page":
            try { await ctx.invoke("open_access_token_page"); } catch (error) { ctx.toast(error, "error"); }
            break;
          case "bangumi-logout": await logoutBangumi(); break;
          default: return false;
        }
        return true;
      }

      async function handleSubmit(form) {
        if (form.id === "online-search-form") {
          const keyword = String(new FormData(form).get("keyword") || "").trim();
          await loadOnline(keyword, s.online.type, 0);
          return true;
        }
        if (form.id === "access-token-form") {
          await saveAccessToken(form);
          return true;
        }
        if (form.id === "watch-link-form") {
          await saveWatchLink(form);
          return true;
        }
        if (form.id === "bind-form") {
          const id = Number(new FormData(form).get("subjectId"));
          if (!Number.isSafeInteger(id) || id <= 0) {
            toast("请输入有效的 Bangumi ID", "error");
            return true;
          }
          try {
            updateItem(await invoke("match_local", { path: form.dataset.path, subjectId: id }));
            render();
            toast("已按 Bangumi ID 绑定");
          } catch (error) {
            toast(error, "error");
          }
          return true;
        }
        return false;
      }

      function handleChange(target) {
        if (target.id !== "watch-quality") return;
        const level = Number(target.value);
        if (!s.watch.hls || !Number.isInteger(level) || level < -1 || level >= s.watch.levels.length) return;
        s.watch.currentLevel = level;
        s.watch.hls.currentLevel = level;
        setWatchPlayerStatus(level === -1 ? "已切换为自动画质。" : `已切换到 ${watchLevelLabel(s.watch.levels[level], level)}。`);
      }

      return {
        views: ["online", "collection"], heading, renderHtml, renderActions,
        activate, handleAction, handleSubmit, handleChange,
        modalWillRender: stopWatchHls,
        modalDidRender: mountWatchPlayer,
        modalWillClose: closeWatchModal,
        modalHtml: (type) => type === "subject" ? subjectModal() : type === "watch" ? watchModal() : "",
        auth: {
          id: "bangumi",
          label: "Bangumi",
          icon: "compass",
          description: "条目资料、在线浏览与账号授权接口",
          capabilities: ["官方网页登录", "iPhone 扫码打开登录页", "个人访问令牌验证"],
          refresh: refreshBangumiAuth,
          accountHtml: bangumiAccountHtml,
        },
        state: s,
      };
    },
  });
})();
