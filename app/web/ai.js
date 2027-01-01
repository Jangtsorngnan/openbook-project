(function(){
  'use strict';

  const companionOnly = window.OpenBookTransport?.native === true;
  const companionRequest = (url, options) => companionOnly ? OpenBookTransport.request(url, options) : fetch(url, options);
  const STORAGE_KEY = 'obl.ai.config.v1';
  const ENABLE_KEY = 'obl.ai.enabled.v1';
  const DARK_KEY = 'obl.theme.dark.v1';
  const preference = key => { try { return localStorage.getItem(key) === '1'; } catch { return false; } };
  const setPreference = (key, on) => { try { localStorage.setItem(key, on ? '1' : '0'); } catch {} };
  const PRESETS = {
    deepseek: {
      base_url: 'https://api.deepseek.com/v1',
      model: 'deepseek-chat',
      native_web_search: 'none'
    },
    openai: {
      base_url: 'https://api.openai.com/v1',
      model: 'gpt-4o-mini',
      native_web_search: 'none'
    },
    qwen: {
      base_url: 'https://dashscope.aliyuncs.com/compatible-mode/v1',
      model: 'qwen-plus',
      native_web_search: 'qwen'
    },
    kimi: {
      base_url: 'https://api.moonshot.cn/v1',
      model: 'moonshot-v1-auto',
      native_web_search: 'kimi'
    },
    siliconflow: {
      base_url: 'https://api.siliconflow.cn/v1',
      model: 'Qwen/Qwen2.5-72B-Instruct',
      native_web_search: 'none'
    },
    openrouter: {
      base_url: 'https://openrouter.ai/api/v1',
      model: 'deepseek/deepseek-chat-v3-0324',
      native_web_search: 'openrouter'
    },
    zhipu: {
      base_url: 'https://open.bigmodel.cn/api/paas/v4',
      model: 'glm-4-plus',
      native_web_search: 'zhipu'
    },
    custom: {
      base_url: '',
      model: '',
      native_web_search: 'none'
    }
  };

  const STAGE_ORDER = [
    { key: 'planning', label: '1. 拆解研究问题' },
    { key: 'retrieving', label: '2. 多源深度检索' },
    { key: 'gap_check', label: '3. 缺口检查与补检' },
    { key: 'synthesizing', label: '4. 综合撰写报告' }
  ];

  const TOOL_LABELS = {
    search_book: '检索书库原文',
    read_passage: '读取上下文段落',
    list_books: '查阅书目清单',
    create_file: '生成导出文件',
    web_search: '联网检索',
    '$web_search': '模型原生联网'
  };

  const $ = s => document.querySelector(s);
  function el(tag, text, cls) {
    const n = document.createElement(tag);
    if (text != null) n.textContent = text;
    if (cls) n.className = cls;
    return n;
  }

  function defaultConfig() {
    return {
      preset: 'deepseek',
      base_url: PRESETS.deepseek.base_url,
      model: PRESETS.deepseek.model,
      api_key: '',
      native_web_search: 'none',
      extra_body_text: '',
      search_provider: 'tavily',
      search_api_key: '',
      quote_mode:'both', context_selection: true, context_paragraph: true, context_reference: true
    };
  }

  function loadConfig() {
    try {
      const raw = localStorage.getItem(STORAGE_KEY);
      if (!raw) return defaultConfig();
      const parsed = JSON.parse(raw);
      const safe = Object.assign(defaultConfig(), parsed && typeof parsed === 'object' ? parsed : {});
      if(parsed?.quote_mode==='sentence'&&!parsed.quote_mode_chosen)safe.quote_mode='both';
      if(!parsed?.quote_mode&&['selection','paragraph','reference'].some(k=>safe['context_'+k]===false))safe.quote_mode='custom';
      safe.api_key = ''; safe.search_api_key = ''; safe.extra_body_text = '';
      if (!safeBaseUrl(safe.base_url)) safe.base_url = defaultConfig().base_url;
      saveConfig(safe);
      return safe;
    } catch {
      return defaultConfig();
    }
  }

  function safeBaseUrl(value) {
    try {
      const u=new URL(value);
      return !u.username&&!u.password&&!u.search&&!u.hash
        && (u.protocol==='https:' || (u.protocol==='http:' && ['localhost','127.0.0.1','[::1]'].includes(u.hostname)));
    } catch { return false; }
  }

  function saveConfig(cfg) {
    try {
      const { api_key, search_api_key, extra_body_text, ...safe } = cfg;
      localStorage.setItem(STORAGE_KEY, JSON.stringify(safe));
    } catch {}
  }

  function buildLlmPayload(cfg) {
    let extra_body = null;
    if (!companionOnly && cfg.native_web_search === 'custom' && cfg.extra_body_text && cfg.extra_body_text.trim()) {
      extra_body = JSON.parse(cfg.extra_body_text.trim());
    }
    return {
      base_url: (cfg.base_url || '').trim(),
      api_key: (cfg.api_key || '').trim(),
      model: (cfg.model || '').trim(),
      native_web_search: companionOnly ? 'none' : cfg.native_web_search || 'none',
      extra_body
    };
  }

  function buildSearchPayload(cfg) {
    const key = (cfg.search_api_key || '').trim();
    if (!key) return null;
    return {
      provider: (cfg.search_provider || 'tavily').trim(),
      api_key: key
    };
  }

  function hasValidLlm(cfg) {
    return !!(cfg.base_url && cfg.base_url.trim() && cfg.model && cfg.model.trim() && cfg.api_key && cfg.api_key.trim());
  }

  function hasAnyWebSearch(cfg) {
    return (cfg.native_web_search && cfg.native_web_search !== 'none') || !!(cfg.search_api_key && cfg.search_api_key.trim());
  }

  function formatBytes(n) {
    const v = Number(n) || 0;
    if (v >= 1024 * 1024) return (v / (1024 * 1024)).toFixed(1) + ' MiB';
    if (v >= 1024) return Math.max(1, Math.round(v / 1024)) + ' KB';
    return v + ' B';
  }

  function notify(msg) {
    if (window.OpenBookShelf && typeof window.OpenBookShelf.notify === 'function') {
      window.OpenBookShelf.notify(msg);
    }
  }

  function jumpToCitation(bookId, chapterId, blockId) {
    if (!bookId || !chapterId) return;
    const hash = '#/read/' + bookId + '/' + chapterId + (blockId ? '/' + encodeURIComponent(blockId) : '');
    if (location.hash === hash) {
      // Force re-trigger scroll & highlight when already on same citation hash.
      window.dispatchEvent(new HashChangeEvent('hashchange'));
    } else {
      location.hash = hash;
    }
  }

  // ---------- Safe DOM Markdown + Citation Chip Renderer (zero innerHTML) ----------
  function appendInlineNodes(parent, rawLine, citationLookup) {
    const text = String(rawLine || '');
    // Tokenize [[cite:book|ch|blk]], **bold**, and `code` strictly as text nodes + elements.
    const tokenRe = /\[\[cite:([^|\]]+)\|([^|\]]+)\|([^\]]+)\]\]|\*\*([^*\n]+)\*\*|`([^`\n]+)`/g;
    let lastIdx = 0;
    let m;
    while ((m = tokenRe.exec(text)) !== null) {
      if (m.index > lastIdx) {
        parent.append(document.createTextNode(text.slice(lastIdx, m.index)));
      }
      if (m[1] && m[2] && m[3]) {
        const bookId = m[1].trim();
        const chId = m[2].trim();
        const blkId = m[3].trim();
        const key = bookId + '|' + chId + '|' + blkId;
        const meta = citationLookup.get(key);
        const chip = el('button', null, 'ai-cite-chip');
        chip.type = 'button';
        const label = meta
          ? ('[' + meta.id + '] ' + (meta.book_title || bookId) + ' · ' + blkId)
          : (chId + ' · ' + blkId);
        chip.textContent = label;
        chip.title = meta
          ? ('跳转至《' + meta.book_title + '》' + meta.chapter_title + ' (' + blkId + ')' + (meta.excerpt ? '：' + meta.excerpt : ''))
          : ('跳转至 ' + bookId + ' / ' + chId + ' / ' + blkId);
        chip.addEventListener('click', () => jumpToCitation(bookId, chId, blkId));
        parent.append(chip);
      } else if (m[4] != null) {
        parent.append(el('strong', m[4]));
      } else if (m[5] != null) {
        parent.append(el('code', m[5]));
      }
      lastIdx = tokenRe.lastIndex;
    }
    if (lastIdx < text.length) {
      parent.append(document.createTextNode(text.slice(lastIdx)));
    }
  }

  function renderSafeMarkdown(container, markdown, citations) {
    container.replaceChildren();
    const citeMap = new Map();
    for (const c of (citations || [])) {
      citeMap.set(c.book_id + '|' + c.chapter_id + '|' + c.block_id, c);
    }

    const lines = String(markdown || '').replace(/\r\n/g, '\n').split('\n');
    let i = 0;
    while (i < lines.length) {
      const line = lines[i];
      const trimmed = line.trim();
      if (!trimmed) {
        i++;
        continue;
      }

      if (trimmed.startsWith('```')) {
        const codeLines = [];
        i++;
        while (i < lines.length && !lines[i].trim().startsWith('```')) {
          codeLines.push(lines[i]);
          i++;
        }
        if (i < lines.length) i++;
        const pre = el('pre', null, 'ai-code-block');
        pre.append(el('code', codeLines.join('\n')));
        container.append(pre);
        continue;
      }

      const hMatch = trimmed.match(/^(#{1,4})\s+(.+)$/);
      if (hMatch) {
        const lvl = Math.min(4, hMatch[1].length);
        const hTag = lvl === 1 ? 'h3' : lvl === 2 ? 'h4' : 'h5';
        const hEl = el(hTag, null, 'ai-md-h' + lvl);
        appendInlineNodes(hEl, hMatch[2], citeMap);
        container.append(hEl);
        i++;
        continue;
      }

      if (/^[-*_]{3,}$/.test(trimmed)) {
        container.append(el('hr', null, 'ai-md-hr'));
        i++;
        continue;
      }

      if (trimmed.startsWith('>')) {
        const qLines = [];
        while (i < lines.length && lines[i].trim().startsWith('>')) {
          qLines.push(lines[i].trim().replace(/^>\s?/, ''));
          i++;
        }
        const bq = el('blockquote', null, 'ai-md-quote');
        appendInlineNodes(bq, qLines.join('\n'), citeMap);
        container.append(bq);
        continue;
      }

      if (/^[-*+•]\s+/.test(trimmed)) {
        const ul = el('ul', null, 'ai-md-list');
        while (i < lines.length && /^[-*+•]\s+/.test(lines[i].trim())) {
          const li = el('li');
          appendInlineNodes(li, lines[i].trim().replace(/^[-*+•]\s+/, ''), citeMap);
          ul.append(li);
          i++;
        }
        container.append(ul);
        continue;
      }

      if (/^\d+\.\s+/.test(trimmed)) {
        const ol = el('ol', null, 'ai-md-list');
        while (i < lines.length && /^\d+\.\s+/.test(lines[i].trim())) {
          const li = el('li');
          appendInlineNodes(li, lines[i].trim().replace(/^\d+\.\s+/, ''), citeMap);
          ol.append(li);
          i++;
        }
        container.append(ol);
        continue;
      }

      // Paragraph accumulation
      const paraLines = [];
      while (
        i < lines.length &&
        lines[i].trim() &&
        !/^(#{1,4}\s+|```|>|[-*+•]\s+|\d+\.\s+|[-*_]{3,}$)/.test(lines[i].trim())
      ) {
        paraLines.push(lines[i].trim());
        i++;
      }
      const p = el('p', null, 'ai-md-p');
      appendInlineNodes(p, paraLines.join(' '), citeMap);
      container.append(p);
    }
  }

  // ---------- Application State ----------
  let config = loadConfig();
  let enabled = preference(ENABLE_KEY);
  let darkTheme = preference(DARK_KEY);
  let drawerOpen = false;
  let activeTab = 'chat';
  let chatHistory = []; // [{ role, content, citations?, tool_trace?, generated_files?, error? }]
  let attachments = []; // [{ filename, format, char_count, truncated, text }]
  let pinnedQuote = null; // Reader selection snapshot; survives input focus, never navigation.
  let selectedTemplate = 'concept_trace';
  let selectedResearchBookIds = new Set();
  let researchInitializedSelection = false;
  let lastResearchResult = null;
  let chatBusy = false;
  let chatRequest = null;
  let researchBusy = false;
  let testingConnection = false;
  let connectionTest = null;

  const drawer = $('#aiDrawer');
  if (!drawer) return;
  if (companionOnly) {
    const privacy=drawer.querySelector('.ai-privacy-note');
    if(privacy)privacy.textContent='确认后仅发送本次问题、会话历史和勾选的阅读内容。密钥只保留在当前页面，手动关闭伴读、停用或刷新即清除。';
  }

  const shelfBtn = $('#aiToggleShelf');
  const readerBtn = $('#aiToggleReader');

  const enableControl = $('#aiEnabled');
  const themeControl = $('#darkThemeEnabled');
  const preferences = $('#preferences');
  const openShortcut = $('#aiOpenShortcut');
  function openFromPreferences() {
    if(!enabled||!document.body.classList.contains('reading'))return;
    if(preferences?.open)preferences.close();
    openDrawer('chat');
    readerBtn?.focus({preventScroll:true});
  }
  function syncPreferences() {
    document.documentElement.classList.toggle('ai-enabled', enabled);
    document.documentElement.classList.toggle('dark-theme', darkTheme);
    if(enableControl) enableControl.checked = enabled;
    if(themeControl) themeControl.checked = darkTheme;
    for(const btn of [readerBtn, $('#blk-ask-ai'), openShortcut].filter(Boolean)) btn.hidden = !enabled;
    if(shelfBtn)shelfBtn.hidden=true;
    if(!enabled) { config.api_key=""; config.search_api_key=""; config.extra_body_text=""; closeDrawer(); populateSettingsForm(); syncConfigIndicators(); }
    window.Reader?.syncAuxPanels();
  }
  enableControl?.addEventListener('change', () => {
    enabled = enableControl.checked;
    if(!enabled){chatRequest?.abort();cancelConnectionTest();}
    setPreference(ENABLE_KEY, enabled);
    syncPreferences();
    if(enabled)openFromPreferences();
  });
  if(themeControl) themeControl.addEventListener('change', () => { darkTheme = themeControl.checked; setPreference(DARK_KEY, darkTheme); syncPreferences(); });
  function syncToggleButtons() {
    for (const btn of [shelfBtn, readerBtn].filter(Boolean)) {
      btn.setAttribute('aria-expanded', String(drawerOpen));
      btn.classList.toggle('active', drawerOpen);
    }
    document.body.classList.toggle('ai-open', drawerOpen);
    window.Reader?.syncAuxPanels();
  }

  function openDrawer(tab) {
    if(!enabled||!document.body.classList.contains('reading')) return;
    drawerOpen = true;
    setPreference('obl.ai.open',true);
    captureSelection();
    drawer.hidden = false;
    if (tab) switchTab(tab);
    syncToggleButtons();
    syncContextStrip();
    syncResearchSources();
    syncConfigIndicators();
  }

  function closeDrawer(remember=true) {
    if(remember)setPreference('obl.ai.open',false);
    if(companionOnly&&remember){
      // Abort the local consumer so late replies cannot restore the key or appear
      // in the drawer. A request already sent to the provider may still complete.
      chatRequest?.abort();cancelConnectionTest();
      config.api_key='';config.search_api_key='';config.extra_body_text='';
      populateSettingsForm();$('#aiSettingsStatus').hidden=true;syncConfigIndicators();
    }
    drawerOpen = false;
    pinnedQuote = null;
    drawer.hidden = true;
    syncToggleButtons();
  }

  function toggleDrawer() {
    if (drawerOpen) closeDrawer();
    else openDrawer();
  }

  function switchTab(tab) {
    activeTab = tab;
    drawer.querySelector('.ai-head h2').textContent=tab==='chat'?'AI 伴读':tab==='research'?'深度研究':'AI 设置';
    for (const btn of drawer.querySelectorAll('.ai-tab')) {
      const on = btn.dataset.aiTab === tab;
      btn.classList.toggle('active', on);
      btn.setAttribute('aria-selected', String(on));
    }
    $('#aiTabChat').hidden = tab !== 'chat';
    $('#aiTabResearch').hidden = tab !== 'research';
    $('#aiTabSettings').hidden = tab !== 'settings';
    if (tab === 'research') syncResearchSources();
    syncConfigIndicators();
  }

  function getReaderContextSafe() {
    const r = window.Reader || (typeof Reader !== 'undefined' ? Reader : null);
    if (r && typeof r.getAiContext === 'function') {
      return r.getAiContext();
    }
    return null;
  }

  function getVisibleBooks() {
    if (window.OpenBookShelf && typeof window.OpenBookShelf.getBooks === 'function') {
      return window.OpenBookShelf.getBooks();
    }
    return [];
  }

  const unavailableReason=()=>window.OpenBookShelf?.aiUnavailableReason?.()||'';
  function syncConfigIndicators() {
    const ok = hasValidLlm(config);
    const unavailable = unavailableReason();
    $('#aiConfigWarn').hidden = !unavailable&&ok;
    $('#aiConfigNotice').textContent = unavailable||'尚未配置 API Key';
    $('#aiPrompt').placeholder=unavailable?'此处只读 · 见 AI 设置':'输入问题…';
    $('#aiPrompt').disabled=!!unavailable;
    $('#aiSendBtn').disabled = chatBusy||!!unavailable;
    $('#drRunBtn').disabled = researchBusy||!!unavailable;
    $('#aiTestBtn').disabled = !!unavailable||testingConnection;
    $('#aiFileInput').disabled = $('#drFileInput').disabled = companionOnly||!!unavailable;
    const cap = $('#aiModelCaption');
    if (cap) {
      if (ok) {
        const webNote = companionOnly ? ' · 仅所选上下文' : hasAnyWebSearch(config) ? ' · 联网可用' : ' · 仅书库与附件';
        cap.textContent = config.model + webNote;
      } else {
        cap.textContent = '';
      }
    }
    const webLabel = $('#drWebLabel');
    if (webLabel) {
      webLabel.textContent = hasAnyWebSearch(config)
        ? '结合联网搜索补充背景（已就绪）'
        : '结合联网搜索补充背景（当前未配置联网，勾选将自动跳过）';
    }
  }

  const scopeOf=ctx=>ctx?JSON.stringify([ctx.book_id,ctx.reader_chapter_id,ctx.reader_edition,ctx.edition,ctx.reader_mode,ctx.reader_language,ctx.reader_reference]):'';
  function captureSelection(live=getReaderContextSafe()){
    if(pinnedQuote&&scopeOf(pinnedQuote)!==scopeOf(live)) pinnedQuote=null;
    if(drawerOpen&&live?.selected_text)pinnedQuote=live;
    return pinnedQuote||live;
  }
  function contextPayload(ctx){
    if(!ctx)return null;
    if(config.quote_mode!=='custom'){
      const blocks=[];
      for(const b of ctx.blocks||[]){
        const {chapter_id,block_id}=b;
        const ref=b.onReference?b.paragraph:b.reference;
        const edition=b.onReference?(b.language==='original'?'source':b.edition):b.reference_edition;
        const translation=b.onReference?b.reference:b.paragraph;
        const word=config.quote_mode==='sentence'&&ctx.selected_text&&ctx.blocks.length===1&&b.sentence;
        if(config.quote_mode!=='selection'){
          if(ref)blocks.push({chapter_id,block_id,edition,language:edition==='source'?'original':'translation',paragraph:ref});
          if(translation)blocks.push({chapter_id,block_id,edition:ctx.edition,language:'translation',
            paragraph:word?(b.onReference?'【译文对应句，近似定位】':'【译文所在句】')+word:translation});
        }
      }
      return {edition:ctx.edition,blocks,...(ctx.selected_text?{selection:ctx.selected_text,selection_language:ctx.selection_language}:{})};
    }
    const blocks=(ctx.blocks||[]).map(b=>({
      chapter_id:b.chapter_id,block_id:b.block_id,edition:b.edition,language:b.language,
      ...(config.context_paragraph&&b.paragraph?{paragraph:b.paragraph}:{}),
      ...(config.context_reference&&b.reference?{reference:b.reference,...(b.reference_edition?{reference_edition:b.reference_edition}:{})}:{})
    }));
    return {edition:ctx.edition,
      ...(config.context_selection&&ctx.selected_text?{
        selection:ctx.selected_text,selection_language:ctx.selection_language}:{}),blocks};
  }
  let contextStamp='';
  function syncContextStrip() {
    const strip = $('#aiContextStrip');
    const ctx=captureSelection();
    const payload=contextPayload(ctx);
    const excerpt=payload?.selection||'';
    const mode=config.quote_mode;
    const stamp=JSON.stringify([ctx?.book_id,ctx?.chapter_id,ctx?.block_id,!!pinnedQuote,mode,payload]);
    if(stamp===contextStamp)return;
    contextStamp=stamp;
    strip.replaceChildren();
    strip.hidden=!ctx?.book_id||(!excerpt&&!payload.blocks.some(b=>b.paragraph||b.reference));
    if(strip.hidden)return;
    const row=el('div',null,'ai-ctx-row');
    const preview=el('details',null,'ai-quote-preview');
    preview.append(el('summary',(ctx.block_id||ctx.chapter_id)+(excerpt?' · '+excerpt:''),'ai-ctx-meta'));
    const parts=[];
    for(const b of payload.blocks){
      if(b.paragraph)parts.push((mode==='custom'||b.paragraph.startsWith('【')?'':b.edition===ctx.edition?'译文 · ':'参照 · ')+b.paragraph);
      if(b.reference)parts.push(b.reference);
    }
    if(excerpt)parts.push('选区 · '+excerpt);
    preview.append(el('div',parts.join('\n\n'),'ai-ctx-quote'));
    row.append(preview);
    preview.ontoggle=()=>strip.classList.toggle('expanded',preview.open);
    strip.classList.remove('expanded');
    if(pinnedQuote){
      const clearPin=el('button','移除引用','ai-text-btn');
      clearPin.type='button';
      clearPin.addEventListener('click',()=>{
        pinnedQuote=null;
        if(getReaderContextSafe()?.selected_text)window.getSelection()?.removeAllRanges();
        syncContextStrip();
      });
      row.append(clearPin);
    }
    strip.append(row);
  }

  function renderAttachmentChips() {
    for (const containerId of ['#aiAttachChips', '#drAttachChips']) {
      const wrap = $(containerId);
      if (!wrap) continue;
      wrap.replaceChildren();
      if (!attachments.length) {
        wrap.hidden = true;
        continue;
      }
      wrap.hidden = false;
      attachments.forEach((att, idx) => {
        const chip = el('span', null, 'ai-attach-chip');
        const label = att.filename + ' · ' + att.char_count + ' 字' + (att.truncated ? '（已截断）' : '');
        chip.append(el('span', label));
        const rm = el('button', '×', 'ai-chip-rm');
        rm.type = 'button';
        rm.title = '移除参考附件';
        rm.setAttribute('aria-label', '移除 ' + att.filename);
        rm.addEventListener('click', () => {
          attachments.splice(idx, 1);
          renderAttachmentChips();
          syncResearchSources();
        });
        chip.append(rm);
        wrap.append(chip);
      });
    }
  }

  async function uploadAttachments(fileList) {
    const files = [...(fileList || [])];
    if (!enabled || !files.length) return;
    if (!window.confirm('附件将上传至当前开放书库服务解析，并可在问答时发送至外部 AI。确定继续？')) return;
    const status = $('#aiAttachStatus');
    for (const file of files) {
      if (attachments.length >= 6) {
        notify('单次会话最多附加 6 份参考文档');
        break;
      }
      if (status) status.textContent = '正在提取《' + file.name + '》…';
      try {
        const resp = await fetch('/api/ai/extract-file?filename=' + encodeURIComponent(file.name), {
          method: 'POST',
          headers: {
            'Content-Type': 'application/octet-stream',
            'X-OBL': '1',
            'X-File-Name': encodeURIComponent(file.name)
          },
          body: file,
          cache: 'no-store'
        });
        const data = await resp.json().catch(() => ({}));
        if (!resp.ok) throw Error(typeof data.detail === 'string' ? data.detail : '文档提取失败');
        attachments.push({
          filename: data.filename || file.name,
          format: data.format || '',
          char_count: data.char_count || (data.text || '').length,
          truncated: !!data.truncated,
          text: data.text || ''
        });
        renderAttachmentChips();
        syncResearchSources();
        notify('已提取参考文档：' + (data.filename || file.name));
      } catch (err) {
        notify(err.message || '文档提取失败');
      } finally {
        if (status) status.textContent = '';
      }
    }
  }

  async function exportMarkdownDoc(format, title, markdownContent, baseFilename) {
    try {
      const resp = await fetch('/api/ai/export', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json', 'X-OBL': '1' },
        body: JSON.stringify({
          filename: baseFilename || title || 'openbook-export',
          format,
          title: title || 'OpenBook AI 报告',
          markdown_content: markdownContent
        }),
        cache: 'no-store'
      });
      const data = await resp.json().catch(() => ({}));
      if (!resp.ok) throw Error(typeof data.detail === 'string' ? data.detail : '导出失败');
      const a = document.createElement('a');
      a.href = data.download_url;
      a.download = data.filename || ('export.' + format);
      document.body.appendChild(a);
      a.click();
      a.remove();
      notify('已生成 ' + (data.filename || format.toUpperCase()));
    } catch (err) {
      notify(err.message || '导出文档失败');
    }
  }

  // ---------- Companion Chat Rendering & Request ----------
  function renderChatMessages() {
    const list = $('#aiMessages');
    list.replaceChildren();
    if (!chatHistory.length) {
      const empty = el('div', null, 'ai-empty-state');
      empty.append(
        el('p', '从正在阅读的文字开始提问。', 'ai-empty-title')
      );
      list.append(empty);
      return;
    }

    for (const msg of chatHistory) {
      const wrap = el('div', null, 'ai-msg ai-msg-' + msg.role + (msg.error ? ' is-error' : ''));
      const head = el('div', null, 'ai-msg-role');
      head.textContent = msg.role === 'user' ? '你' : 'AI 伴读';
      wrap.append(head);

      if (msg.role === 'user') {
        const body = el('div', msg.content, 'ai-msg-user-text');
        wrap.append(body);
      } else {
        if (msg.tool_trace && msg.tool_trace.length) {
          const det = el('details', null, 'ai-trace');
          const sum = el('summary', '查阅过程（' + msg.tool_trace.length + ' 步工具调用）');
          det.append(sum);
          const ul = el('ul');
          for (const t of msg.tool_trace) {
            const label = TOOL_LABELS[t.tool] || t.tool;
            const li = el('li', label + '：' + t.summary + (t.result_count ? '（' + t.result_count + ' 项）' : ''));
            ul.append(li);
          }
          det.append(ul);
          wrap.append(det);
        }

        const mdBox = el('div', null, 'ai-md-body');
        renderSafeMarkdown(mdBox, msg.content, msg.citations || []);
        wrap.append(mdBox);

        if (msg.generated_files && msg.generated_files.length) {
          const filesWrap = el('div', null, 'ai-gen-files');
          for (const f of msg.generated_files) {
            const card = el('a', null, 'ai-file-card');
            card.href = f.download_url;
            card.download = f.filename;
            const left = el('div', null, 'ai-file-info');
            left.append(
              el('strong', f.filename),
              el('small', (f.format || '').toUpperCase() + ' · ' + formatBytes(f.size_bytes))
            );
            card.append(left, el('span', '下载', 'ai-file-dl'));
            filesWrap.append(card);
          }
          wrap.append(filesWrap);
        }

        if (!companionOnly && !msg.error && msg.content) {
          const foot = el('div', null, 'ai-msg-actions');
          foot.append(el('span', '导出本条回复：', 'ai-caption'));
          for (const fmt of ['md', 'docx', 'pdf']) {
            const btn = el('button', fmt.toUpperCase(), 'ai-export-btn');
            btn.type = 'button';
            btn.addEventListener('click', () => exportMarkdownDoc(fmt, 'OpenBook 伴读笔记', msg.content, '伴读笔记'));
            foot.append(btn);
          }
          wrap.append(foot);
        }
      }
      list.append(wrap);
    }
    list.scrollTop = list.scrollHeight;
  }

  async function sendChatMessage() {
    if (!enabled || chatBusy || unavailableReason()) return;
    const input = $('#aiPrompt');
    const text = input.value.trim();
    if (!text) return;
    if (!hasValidLlm(config)) {
      switchTab('settings');
      notify('请先配置你的 OpenAI 兼容 API Key');
      return;
    }

    let llmPayload;
    try {
      llmPayload = buildLlmPayload(config);
    } catch {
      notify('自定义 JSON 扩展体格式有误，请在 AI 设置中检查');
      switchTab('settings');
      return;
    }

    const ctx=captureSelection();
    const context=contextPayload(ctx);
    syncContextStrip();
    if(context&&(context.blocks.length>16||
      [context.selection,...context.blocks.flatMap(b=>[b.paragraph,b.reference])]
        .reduce((n,t)=>n+(t?Array.from(t).length:0),0)>16000)){
      notify('附带的阅读上下文过长，请缩短选段或取消部分上下文设置。');
      return;
    }
    const quote=config.quote_mode!=='custom'&&context?.selection?
      '选区（仅作引用）：'+JSON.stringify(context.selection)+'\n\n':'';
    if(Array.from(quote+text).length>8000){notify('选区或问题过长，请缩短后重试');return;}
    if (!companionOnly && !window.confirm('确认将问题、聊天历史和当前附带的阅读上下文发给你配置的外部 AI/API？AI 还可能按需查阅书库原文、译文、附件及已配置的搜索服务。')) return;
    chatHistory.push({ role: 'user', content: text });
    input.value = '';
    renderChatMessages();

    const apiMessages = chatHistory
      .filter(m => !m.error && (m.role === 'user' || m.role === 'assistant'))
      .slice(-16)
      .map(m => ({ role: m.role, content: m.content }));

    // The server puts structured blocks before the user's question. Keep the
    // selected words last, after the reference and translation, for presets.
    if(quote){
      apiMessages.at(-1).content=quote+text;
      delete context.selection;
      delete context.selection_language;
    }
    chatBusy = true;
    const request = chatRequest = new AbortController();
    const sendBtn = $('#aiSendBtn');
    sendBtn.disabled = true;
    sendBtn.textContent = '思考中…';

    const loadingNode = el('div', companionOnly ? '正在等待回复…' : '正在检索书库并生成回答…', 'ai-loading-note');
    $('#aiMessages').append(loadingNode);
    $('#aiMessages').scrollTop = $('#aiMessages').scrollHeight;

    try {
      const resp = await companionRequest('/api/ai/chat', {
        method: 'POST',
        signal: request.signal,
        headers: { 'Content-Type': 'application/json', 'X-OBL': '1' },
        body: JSON.stringify({
          llm: llmPayload,
          search: companionOnly ? null : buildSearchPayload(config),
          messages: apiMessages,
          book_id: ctx && ctx.book_id ? ctx.book_id : null,
          chapter_id: ctx && ctx.chapter_id ? ctx.chapter_id : null,
          context,
          attachments: attachments.map(a => ({ filename: a.filename, text: a.text }))
        }),
        cache: 'no-store'
      });
      const data = await resp.json().catch(() => ({}));
      if(request.signal.aborted)return;
      if (!resp.ok) throw Error(typeof data.detail === 'string' ? data.detail : 'AI 请求失败');
      chatHistory.push({
        role: 'assistant',
        content: data.answer || '',
        citations: data.citations || [],
        tool_trace: data.tool_trace || [],
        generated_files: data.generated_files || []
      });
    } catch (err) {
      if(request.signal.aborted)return;
      chatHistory.push({
        role: 'assistant',
        content: err.message || '请求失败，请检查 AI 设置后重试',
        error: true
      });
    } finally {
      chatRequest = null;
      chatBusy = false;
      sendBtn.disabled = !!unavailableReason();
      sendBtn.textContent = '发送';
      renderChatMessages();
    }
  }

  // ---------- NotebookLM Deep Research UI & Live SSE Stream ----------
  function syncResearchSources() {
    const books = getVisibleBooks();
    const list = $('#drBookList');
    if (!list) return;

    const validIds = new Set(books.map(b => b.id));
    for (const id of [...selectedResearchBookIds]) {
      if (!validIds.has(id)) selectedResearchBookIds.delete(id);
    }

    if (!researchInitializedSelection && books.length) {
      researchInitializedSelection = true;
      const ctx = getReaderContextSafe();
      if (ctx && ctx.book_id && validIds.has(ctx.book_id)) {
        selectedResearchBookIds.add(ctx.book_id);
      } else {
        for (const b of books.slice(0, Math.min(4, books.length))) {
          selectedResearchBookIds.add(b.id);
        }
      }
    }

    list.replaceChildren();
    for (const b of books) {
      const lbl = el('label', null, 'dr-book-item');
      const cb = el('input');
      cb.type = 'checkbox';
      cb.value = b.id;
      cb.checked = selectedResearchBookIds.has(b.id);
      cb.addEventListener('change', () => {
        if (cb.checked) selectedResearchBookIds.add(b.id);
        else selectedResearchBookIds.delete(b.id);
        updateResearchSourceSummary();
      });
      const titleSpan = el('span', b.title, 'dr-book-title');
      const sub = el('small', b.author || (b.count + ' 章'), 'dr-book-meta');
      lbl.append(cb, titleSpan, sub);
      list.append(lbl);
    }
    updateResearchSourceSummary();
  }

  function updateResearchSourceSummary() {
    const elSum = $('#drSourceSummary');
    if (!elSum) return;
    const bCount = selectedResearchBookIds.size;
    const aCount = attachments.length;
    elSum.textContent = bCount + ' 本书' + (aCount ? ' · ' + aCount + ' 份文档' : '');
  }

  function initTimeline() {
    const tl = $('#drTimeline');
    tl.replaceChildren();
    for (const st of STAGE_ORDER) {
      const item = el('div', null, 'dr-stage status-pending');
      item.dataset.stage = st.key;
      const head = el('div', null, 'dr-stage-head');
      head.append(el('span', null, 'dr-dot'), el('strong', st.label), el('span', '等待中', 'dr-stage-badge'));
      const detail = el('div', '', 'dr-stage-detail');
      const extra = el('div', null, 'dr-stage-extra');
      item.append(head, detail, extra);
      tl.append(item);
    }
    tl.hidden = false;
  }

  function updateTimelineStage(data) {
    const tl = $('#drTimeline');
    const item = tl.querySelector('[data-stage="' + data.stage + '"]');
    if (!item) return;
    const st = data.status === 'done' ? 'done' : 'running';
    item.className = 'dr-stage status-' + st;
    const badge = item.querySelector('.dr-stage-badge');
    if (badge) badge.textContent = st === 'done' ? '已完成' : '进行中';
    const detail = item.querySelector('.dr-stage-detail');
    if (detail) detail.textContent = data.detail || '';

    const extra = item.querySelector('.dr-stage-extra');
    if (extra && data.sub_questions && data.sub_questions.length) {
      extra.replaceChildren();
      const ul = el('ul', null, 'dr-subq-list');
      for (const sq of data.sub_questions) {
        ul.append(el('li', sq.question));
      }
      extra.append(ul);
    }
    if (extra && data.evidence_stats) {
      const s = data.evidence_stats;
      const statLine = el(
        'div',
        '已收集：' + s.book_passages + ' 段书库原文（' + s.books_covered + ' 本书）'
        + (s.attachment_chunks ? ' · ' + s.attachment_chunks + ' 段参考文档' : '')
        + (s.web_results ? ' · ' + s.web_results + ' 条联网结果' : ''),
        'dr-stage-stat'
      );
      extra.replaceChildren(statLine);
    }
  }

  function renderResearchReport(result) {
    lastResearchResult = result;
    const card = $('#drReportCard');
    $('#drReportTitle').textContent = result.topic || '深度研究报告';

    const stats = result.evidence_stats || {};
    const statsRow = $('#drStatsRow');
    statsRow.replaceChildren(
      el('span', '书库证据 ' + (stats.book_passages || 0) + ' 段'),
      el('span', '覆盖 ' + (stats.books_covered || 0) + ' 本书'),
      el('span', '附件 ' + (stats.attachment_chunks || 0) + ' 段'),
      el('span', '联网 ' + (stats.web_results || 0) + ' 条'),
      el('span', '可跳转引注 ' + ((result.citations || []).length) + ' 处')
    );

    renderSafeMarkdown($('#drReportBody'), result.report || '', result.citations || []);

    const citeWrap = $('#drCitationsWrap');
    const citeList = $('#drCitationsList');
    citeList.replaceChildren();
    const citations = result.citations || [];
    if (citations.length) {
      for (const c of citations) {
        const li = el('li');
        const btn = el('button', null, 'dr-cite-row');
        btn.type = 'button';
        btn.append(
          el('strong', '《' + c.book_title + '》· ' + c.chapter_title + ' (' + c.block_id + ')'),
          el('span', c.excerpt || '', 'dr-cite-excerpt')
        );
        btn.addEventListener('click', () => jumpToCitation(c.book_id, c.chapter_id, c.block_id));
        li.append(btn);
        citeList.append(li);
      }
      citeWrap.hidden = false;
    } else {
      citeWrap.hidden = true;
    }
    card.hidden = false;
  }

  async function runDeepResearch() {
    if (!enabled || researchBusy || unavailableReason()) return;
    const topic = $('#drTopic').value.trim();
    if (!topic) {
      notify('请先输入研究主题');
      $('#drTopic').focus();
      return;
    }
    if (!hasValidLlm(config)) {
      switchTab('settings');
      notify('请先配置你的 OpenAI 兼容 API Key');
      return;
    }
    let llmPayload;
    try {
      llmPayload = buildLlmPayload(config);
    } catch {
      notify('自定义 JSON 扩展体格式有误，请在 AI 设置中检查');
      switchTab('settings');
      return;
    }

    if (!window.confirm('深度研究会将问题、相关书籍段落及附件发送给您配置的外部 AI 或搜索服务。确定继续？')) return;
    const errBox = $('#drError');
    errBox.hidden = true;
    errBox.textContent = '';
    $('#drReportCard').hidden = true;
    lastResearchResult = null;
    initTimeline();

    researchBusy = true;
    const runBtn = $('#drRunBtn');
    runBtn.disabled = true;
    runBtn.textContent = '研究中…';

    try {
      const resp = await fetch('/api/ai/deep-research', {
        method: 'POST',
        headers: {
          'Content-Type': 'application/json',
          'Accept': 'text/event-stream',
          'X-OBL': '1'
        },
        body: JSON.stringify({
          llm: llmPayload,
          search: companionOnly ? null : buildSearchPayload(config),
          topic,
          template: selectedTemplate,
          book_ids: [...selectedResearchBookIds],
          attachments: attachments.map(a => ({ filename: a.filename, text: a.text })),
          use_web_search: $('#drUseWeb').checked,
          stream: true
        }),
        cache: 'no-store'
      });

      const ct = resp.headers.get('content-type') || '';
      if (!resp.ok) {
        const data = await resp.json().catch(() => ({}));
        throw Error(typeof data.detail === 'string' ? data.detail : '深度研究请求失败');
      }

      if (ct.includes('application/json')) {
        const result = await resp.json();
        for (const s of (result.stages || [])) {
          updateTimelineStage({ stage: s.stage, status: 'done', label: s.label, detail: s.detail });
        }
        renderResearchReport(result);
        return;
      }

      const reader = resp.body.getReader();
      const decoder = new TextDecoder('utf-8');
      let buffer = '';
      let gotComplete = false;

      const handleChunkBlock = block => {
        const lines = block.split('\n');
        const dataLines = [];
        for (const l of lines) {
          if (l.startsWith('data:')) dataLines.push(l.slice(5).trimStart());
        }
        if (!dataLines.length) return;
        const raw = dataLines.join('\n');
        let ev;
        try { ev = JSON.parse(raw); } catch { return; }
        if (ev.event === 'stage' && ev.data) {
          updateTimelineStage(ev.data);
        } else if (ev.event === 'complete' && ev.data) {
          gotComplete = true;
          renderResearchReport(ev.data);
        } else if (ev.event === 'error' && ev.data) {
          throw Error(ev.data.detail || '深度研究执行失败');
        }
      };

      while (true) {
        const { value, done } = await reader.read();
        if (done) break;
        buffer += decoder.decode(value, { stream: true }).replace(/\r\n/g, '\n');
        let sepIdx;
        while ((sepIdx = buffer.indexOf('\n\n')) !== -1) {
          const block = buffer.slice(0, sepIdx);
          buffer = buffer.slice(sepIdx + 2);
          handleChunkBlock(block);
        }
      }
      if (buffer.trim()) handleChunkBlock(buffer);
      if (!gotComplete) {
        throw Error('研究流提前中断，未收到完整报告');
      }
    } catch (err) {
      errBox.textContent = err.message || '深度研究执行失败';
      errBox.hidden = false;
    } finally {
      researchBusy = false;
      runBtn.disabled = !!unavailableReason();
      runBtn.textContent = '开始深度研究';
    }
  }

  // ---------- Settings Form ----------
  function populateSettingsForm() {
    $('#aiPreset').value = config.preset || 'custom';
    $('#aiBaseUrl').value = config.base_url || '';
    $('#aiModel').value = config.model || '';
    $('#aiApiKey').value = config.api_key || '';
    $('#aiNativeSearch').value = config.native_web_search || 'none';
    $('#aiExtraBody').value = config.extra_body_text || '';
    $('#aiExtraBodyWrap').hidden = (config.native_web_search || 'none') !== 'custom';
    $('#aiSearchProvider').value = config.search_provider || 'tavily';
    $('#aiSearchKey').value = config.search_api_key || '';
    $('#aiQuoteMode').value=config.quote_mode;
    $('.ai-context-settings').hidden=config.quote_mode!=='custom';
    for(const key of ['selection','paragraph','reference']){
      $('#aiContext'+key[0].toUpperCase()+key.slice(1)).checked=config['context_'+key]!==false;
    }
  }

  function readSettingsForm() {
    return {
      quote_mode:$('#aiQuoteMode').value,quote_mode_chosen:true,
      preset: $('#aiPreset').value,
      base_url: $('#aiBaseUrl').value.trim(),
      model: $('#aiModel').value.trim(),
      api_key: $('#aiApiKey').value.trim(),
      native_web_search: $('#aiNativeSearch').value,
      extra_body_text: $('#aiExtraBody').value.trim(),
      search_provider: $('#aiSearchProvider').value,
      search_api_key: $('#aiSearchKey').value.trim(),
      context_selection: $('#aiContextSelection').checked,
      context_paragraph: $('#aiContextParagraph').checked,
      context_reference: $('#aiContextReference').checked
    };
  }

  function showSettingsStatus(text, isError) {
    const box = $('#aiSettingsStatus');
    box.textContent = text;
    box.className = 'ai-settings-status ' + (isError ? 'err' : 'ok');
    box.hidden = false;
  }

  // ---------- Event Wiring ----------

  if (readerBtn) readerBtn.addEventListener('click', () => drawerOpen?closeDrawer():openDrawer('chat'));
  openShortcut?.addEventListener('click',openFromPreferences);
  $('#aiClose').addEventListener('click', () => {
    closeDrawer();
    readerBtn?.focus({ preventScroll:true });
  });
  $('#aiQuoteMode').onchange=e=>{
    config.quote_mode=e.target.value;config.quote_mode_chosen=true;
    $('.ai-context-settings').hidden=config.quote_mode!=='custom';
    saveConfig(config);syncContextStrip();
  };

  for (const tabBtn of drawer.querySelectorAll('.ai-tab')) {
    tabBtn.addEventListener('click', () => {switchTab(tabBtn.dataset.aiTab);$('#aiTools').open=false;});
  }

  $('#aiFileInput').addEventListener('change', e => {
    uploadAttachments(e.target.files);
    e.target.value = '';
  });
  $('#drFileInput').addEventListener('change', e => {
    uploadAttachments(e.target.files);
    e.target.value = '';
  });

  $('#aiClearChat').addEventListener('click', () => {
    chatRequest?.abort();
    chatHistory = [];
    $('#aiTools').open=false;
    pinnedQuote = null;
    syncContextStrip();
    renderChatMessages();
  });

  $('#aiChatForm').addEventListener('submit', e => {
    e.preventDefault();
    sendChatMessage();
  });
  $('#aiPrompt').addEventListener('keydown', e => {
    if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) {
      e.preventDefault();
      sendChatMessage();
    }
  });

  for (const tplBtn of drawer.querySelectorAll('.dr-tpl')) {
    tplBtn.addEventListener('click', () => {
      selectedTemplate = tplBtn.dataset.tpl || 'concept_trace';
      for (const b of drawer.querySelectorAll('.dr-tpl')) {
        const on = b === tplBtn;
        b.classList.toggle('active', on);
        b.setAttribute('aria-pressed', String(on));
      }
    });
  }

  $('#drPickCurrent').addEventListener('click', () => {
    const ctx = getReaderContextSafe();
    selectedResearchBookIds.clear();
    if (ctx && ctx.book_id) selectedResearchBookIds.add(ctx.book_id);
    else {
      const books = getVisibleBooks();
      if (books.length) selectedResearchBookIds.add(books[0].id);
    }
    syncResearchSources();
  });
  $('#drPickAll').addEventListener('click', () => {
    selectedResearchBookIds.clear();
    for (const b of getVisibleBooks()) selectedResearchBookIds.add(b.id);
    syncResearchSources();
  });
  $('#drPickNone').addEventListener('click', () => {
    selectedResearchBookIds.clear();
    syncResearchSources();
  });
  $('#drRunBtn').addEventListener('click', runDeepResearch);

  for (const expBtn of drawer.querySelectorAll('[data-dr-export]')) {
    expBtn.addEventListener('click', () => {
      if (!lastResearchResult || !lastResearchResult.report) return;
      const fmt = expBtn.dataset.drExport;
      exportMarkdownDoc(
        fmt,
        lastResearchResult.topic || '深度研究报告',
        lastResearchResult.report,
        (lastResearchResult.topic || 'deep-research').slice(0, 48)
      );
    });
  }

  $('#aiPreset').addEventListener('change', () => {
    const presetKey = $('#aiPreset').value;
    $('#aiApiKey').value = '';
    const p = PRESETS[presetKey];
    if (p && presetKey !== 'custom') {
      $('#aiBaseUrl').value = p.base_url;
      $('#aiModel').value = p.model;
      $('#aiNativeSearch').value = p.native_web_search;
      $('#aiExtraBodyWrap').hidden = p.native_web_search !== 'custom';
    }
  });

  $('#aiBaseUrl').addEventListener('change',()=>{if($('#aiBaseUrl').value.trim()!==config.base_url) $('#aiApiKey').value='';});
  $('#aiSearchProvider').addEventListener('change',()=>{$('#aiSearchKey').value='';});

  $('#aiNativeSearch').addEventListener('change', () => {
    $('#aiExtraBodyWrap').hidden = $('#aiNativeSearch').value !== 'custom';
  });

  $('#aiToggleKey').addEventListener('click', () => {
    const inp = $('#aiApiKey');
    const show = inp.type === 'password';
    inp.type = show ? 'text' : 'password';
    $('#aiToggleKey').textContent = show ? '隐藏' : '显示';
  });

  for(const key of ['selection','paragraph','reference']){
    const box=$('#aiContext'+key[0].toUpperCase()+key.slice(1));
    box.addEventListener('change',()=>{
      config['context_'+key]=box.checked;
      saveConfig(config);syncContextStrip();
    });
  }

  function cancelConnectionTest(){
    if(!connectionTest)return;
    connectionTest.abort();
    showSettingsStatus('',false);
  }
  $('#aiSettingsForm').addEventListener('input',cancelConnectionTest);
  $('#aiSettingsForm').addEventListener('submit', e => {
    e.preventDefault();
    cancelConnectionTest();
    const next = readSettingsForm();
    if(!safeBaseUrl(next.base_url)){showSettingsStatus('请输入不含凭据或参数的 HTTPS API 地址',true);return}
    if (next.native_web_search === 'custom' && next.extra_body_text) {
      try {
        const parsed = JSON.parse(next.extra_body_text);
        if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
          throw Error('must be object');
        }
      } catch {
        showSettingsStatus('自定义 JSON 扩展体必须是合法的 JSON 对象', true);
        return;
      }
    }
    config = next;
    saveConfig(config);
    syncConfigIndicators();syncContextStrip();
    showSettingsStatus('普通设置已保存，API Key 仅在本页有效', false);
    notify('AI 设置已保存');
  });

  $('#aiTestBtn').addEventListener('click', async () => {
    if(!enabled||testingConnection||unavailableReason())return;
    const candidate = readSettingsForm();
    if(!safeBaseUrl(candidate.base_url)){showSettingsStatus('请输入不含凭据或参数的 HTTPS API 地址',true);return}
    let llm;
    try {
      llm = buildLlmPayload(candidate);
    } catch {
      showSettingsStatus('自定义 JSON 扩展体格式有误', true);
      return;
    }
    if (!llm.base_url || !llm.model || !llm.api_key) {
      showSettingsStatus('请先填写 Base URL、模型名称与 API Key', true);
      return;
    }
    const btn = $('#aiTestBtn');
    testingConnection = true;
    const request = connectionTest = new AbortController();
    btn.disabled = true;
    btn.textContent = '测试中…';
    showSettingsStatus('正在向模型接口发起连通性校验…', false);
    try {
      const resp = await companionRequest('/api/ai/test', {
        method: 'POST',
        signal: request.signal,
        headers: { 'Content-Type': 'application/json', 'X-OBL': '1' },
        body: JSON.stringify({ llm }),
        cache: 'no-store'
      });
      const data = await resp.json().catch(() => ({}));
      if(request.signal.aborted)return;
      if (!resp.ok) throw Error(typeof data.detail === 'string' ? data.detail : '连接测试失败');
      config = candidate;
      saveConfig(config);
      syncConfigIndicators();
      showSettingsStatus('连接成功 · 模型 ' + (data.model || llm.model) + ' · 耗时 ' + (data.latency_ms || 0) + ' ms', false);
    } catch (err) {
      if(request.signal.aborted)return;
      showSettingsStatus(err.message || '连接测试失败', true);
    } finally {
      connectionTest = null;
      testingConnection = false;
      btn.disabled = !!unavailableReason();
      btn.textContent = '测试连接';
    }
  });

  document.addEventListener('keydown', e => {
    if (e.key === 'Escape' && !e.defaultPrevented && drawerOpen && !document.querySelector('dialog[open]')) {
      const tools=$('#aiTools');
      if(tools.open){
        e.preventDefault();
        tools.open=false;
        tools.querySelector('summary')?.focus({preventScroll:true});
        return;
      }
      const returnFocus=drawer.contains(document.activeElement);
      if(!returnFocus && /^(INPUT|TEXTAREA|SELECT)$/.test(document.activeElement?.tagName))return;
      e.preventDefault();
      closeDrawer();
      if(returnFocus)readerBtn?.focus({preventScroll:true});
    }
  });

  window.addEventListener('openbook:state', () => {
    syncConfigIndicators();
    syncContextStrip();
    syncResearchSources();
  });

  window.OpenBookAI = {
    open: openDrawer,
    close: closeDrawer,
    restore(){if(!drawerOpen&&enabled&&preference('obl.ai.open'))openDrawer('chat');},
    toggle: toggleDrawer,
    refreshContext: syncContextStrip,
    captureSelection,
    focusContext(){pinnedQuote=null;},
    clearContext(){pinnedQuote=null;contextStamp='';},
    invalidateContext(blockId){
      if(pinnedQuote?.blocks.some(b=>b.block_id===blockId))pinnedQuote=null;
      if(drawerOpen)syncContextStrip();
    },
    askWithContext(ctx) {
      if (!enabled) return;
      if (ctx && ctx.book_id) {
        pinnedQuote = ctx;
      }
      openDrawer('chat');
      const promptEl = $('#aiPrompt');
      if (promptEl) promptEl.focus();
    }
  };

  syncPreferences();
  populateSettingsForm();
  syncConfigIndicators();
  renderChatMessages();
  if(enableControl)enableControl.disabled=false;
  if(themeControl)themeControl.disabled=false;
})();
