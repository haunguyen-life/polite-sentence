// PoliteSentence – content script: floating button + suggestion panel on any text box.
(() => {
  if (window.__politeSentenceLoaded) return;
  window.__politeSentenceLoaded = true;

  let showButton = true;
  let target = null;        // current editable element
  let saved = null;         // saved selection info for replacement
  let host, shadow, btn, panel;

  try {
    chrome.runtime.sendMessage({ type: "polite:getSettings" }, (r) => {
      if (chrome.runtime.lastError) return;
      showButton = r?.showButton !== false;
    });
    chrome.storage.onChanged.addListener((c) => {
      if (c.showButton) { showButton = c.showButton.newValue !== false; positionButton(); }
    });
  } catch (_) {}

  // ---------- helpers ----------
  function editableRoot(el) {
    if (!el || el.nodeType !== 1) return null;
    if (el.tagName === "TEXTAREA") return el.readOnly || el.disabled ? null : el;
    if (el.tagName === "INPUT") {
      const t = (el.type || "text").toLowerCase();
      return ["text", "search", ""].includes(t) && !el.readOnly && !el.disabled ? el : null;
    }
    if (el.isContentEditable) {
      let root = el;
      while (root.parentElement && root.parentElement.isContentEditable) root = root.parentElement;
      return root;
    }
    return null;
  }
  const isField = (el) => el.tagName === "TEXTAREA" || el.tagName === "INPUT";

  function deepActive() {
    let a = document.activeElement;
    while (a && a.shadowRoot && a.shadowRoot.activeElement) a = a.shadowRoot.activeElement;
    return a;
  }

  function readText(el) {
    return isField(el) ? el.value : (el.innerText || "").replace(/\u00a0/g, " ");
  }

  // Capture what to replace: the selected part if the user selected some text, otherwise everything.
  function captureSelection(el) {
    if (isField(el)) {
      const s = el.selectionStart ?? 0, e = el.selectionEnd ?? 0;
      if (e > s) return { kind: "field", start: s, end: e, text: el.value.slice(s, e) };
      return { kind: "field", start: 0, end: el.value.length, text: el.value };
    }
    const sel = (el.getRootNode().getSelection?.() || window.getSelection());
    if (sel && sel.rangeCount && !sel.isCollapsed) {
      const r = sel.getRangeAt(0);
      if (el.contains(r.commonAncestorContainer)) {
        return { kind: "ce", range: r.cloneRange(), text: sel.toString() };
      }
    }
    return { kind: "ce", range: null, text: readText(el) };
  }

  function replaceText(el, info, newText) {
    el.focus();
    if (info.kind === "field") {
      el.setSelectionRange(info.start, info.end);
      const ok = document.execCommand && document.execCommand("insertText", false, newText);
      if (!ok || el.value.slice(info.start, info.start + newText.length) !== newText) {
        const proto = el.tagName === "TEXTAREA" ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
        const setter = Object.getOwnPropertyDescriptor(proto, "value").set;
        setter.call(el, el.value.slice(0, info.start) + newText + el.value.slice(info.end));
        el.dispatchEvent(new Event("input", { bubbles: true }));
      }
      return;
    }
    // contenteditable (Slack, Teams, Gmail, Discord...)
    const sel = window.getSelection();
    sel.removeAllRanges();
    let range = info.range;
    if (!range || !el.contains(range.commonAncestorContainer)) {
      range = document.createRange();
      range.selectNodeContents(el);
    }
    sel.addRange(range);
    // 1) Paste event: most rich editors (Slack/Quill, Teams/CKEditor, Lexical, ProseMirror) handle this cleanly.
    let handled = false;
    try {
      const dt = new DataTransfer();
      dt.setData("text/plain", newText);
      const ev = new ClipboardEvent("paste", { clipboardData: dt, bubbles: true, cancelable: true });
      el.dispatchEvent(ev);
      handled = ev.defaultPrevented;
    } catch (_) {}
    // 2) Fallback: insertText keeps undo history and fires input events.
    if (!handled) {
      const ok = document.execCommand("insertText", false, newText);
      if (!ok) {
        range.deleteContents();
        range.insertNode(document.createTextNode(newText));
        el.dispatchEvent(new InputEvent("input", { bubbles: true, inputType: "insertText", data: newText }));
      }
    }
  }

  // ---------- UI ----------
  function ensureUI() {
    if (host) return;
    host = document.createElement("polite-sentence-ui");
    host.style.cssText = "all:initial;position:fixed;top:0;left:0;z-index:2147483647;";
    shadow = host.attachShadow({ mode: "closed" });
    shadow.innerHTML = `
      <style>
        :host{all:initial}
        *{box-sizing:border-box;font-family:-apple-system,BlinkMacSystemFont,"Segoe UI",Roboto,"Helvetica Neue",Arial,sans-serif}
        .btn{position:fixed;width:26px;height:26px;border-radius:13px;border:none;cursor:pointer;
          background:#5b5bd6;color:#fff;font-size:14px;line-height:26px;text-align:center;padding:0;
          box-shadow:0 2px 6px rgba(0,0,0,.25);opacity:.85;display:none;transition:opacity .15s,transform .15s}
        .btn:hover{opacity:1;transform:scale(1.08)}
        .panel{position:fixed;width:380px;max-width:calc(100vw - 16px);max-height:70vh;overflow:auto;display:none;
          background:#fff;color:#1c1c1e;border:1px solid #dcdce4;border-radius:12px;box-shadow:0 8px 28px rgba(0,0,0,.22);
          font-size:14px}
        .head{display:flex;align-items:center;justify-content:space-between;padding:10px 12px;border-bottom:1px solid #eee;
          font-weight:600;font-size:13px;color:#5b5bd6;position:sticky;top:0;background:#fff}
        .x{border:none;background:none;font-size:18px;cursor:pointer;color:#888;line-height:1;padding:0 4px}
        .body{padding:8px}
        .item{display:block;width:100%;text-align:left;border:1px solid #e6e6ee;background:#fafaff;border-radius:10px;
          padding:8px 10px;margin:0 0 8px;cursor:pointer;color:inherit;font-size:14px;white-space:pre-wrap;line-height:1.45}
        .item:hover,.item.active{border-color:#5b5bd6;background:#f0f0ff}
        .label{display:block;font-size:11px;font-weight:600;color:#5b5bd6;margin-bottom:3px;text-transform:none}
        .kbd{font-size:11px;color:#999;float:right}
        .muted{color:#777;font-size:13px;padding:10px 4px}
        .err{color:#b42318;font-size:13px;padding:10px 4px}
        .row{display:flex;gap:8px;padding:0 8px 10px}
        .small{border:1px solid #dcdce4;background:#fff;border-radius:8px;padding:5px 10px;font-size:12px;cursor:pointer;color:#333}
        .small:hover{border-color:#5b5bd6}
        .spin{display:inline-block;width:14px;height:14px;border:2px solid #ccc;border-top-color:#5b5bd6;border-radius:50%;
          animation:r 0.8s linear infinite;vertical-align:-2px;margin-right:6px}
        @keyframes r{to{transform:rotate(360deg)}}
        @media (prefers-color-scheme: dark){
          .panel{background:#1f1f23;color:#eee;border-color:#3a3a44}.head{background:#1f1f23;border-color:#333}
          .item{background:#26262d;border-color:#3a3a44}.item:hover,.item.active{background:#2e2e40}
          .small{background:#26262d;color:#ddd;border-color:#3a3a44}.muted{color:#aaa}
        }
      </style>
      <button class="btn" title="Gợi ý câu lịch sự (Ctrl/⌘+Shift+Y)">✨</button>
      <div class="panel" role="dialog" aria-label="Gợi ý câu lịch sự">
        <div class="head"><span>✨ Phiên bản lịch sự</span><button class="x" title="Đóng (Esc)">×</button></div>
        <div class="body"></div>
        <div class="row"></div>
      </div>`;
    btn = shadow.querySelector(".btn");
    panel = shadow.querySelector(".panel");
    // keep focus/selection inside the editor while clicking our UI
    shadow.addEventListener("mousedown", (e) => e.preventDefault());
    btn.addEventListener("click", () => trigger());
    shadow.querySelector(".x").addEventListener("click", closePanel);
    (document.body || document.documentElement).appendChild(host);
  }

  function positionButton() {
    if (!btn) return;
    if (!showButton || !target || !target.isConnected || panelOpen() || readText(target).trim().length < 2) {
      btn.style.display = "none"; return;
    }
    const r = target.getBoundingClientRect();
    if (r.width < 60 || r.height < 14 || r.bottom < 0 || r.top > innerHeight) { btn.style.display = "none"; return; }
    const top = Math.max(4, Math.min(r.top + 4, innerHeight - 30));
    const left = Math.max(4, Math.min(r.right - 32, innerWidth - 30));
    btn.style.top = top + "px";
    btn.style.left = left + "px";
    btn.style.display = "block";
  }

  const panelOpen = () => panel && panel.style.display === "block";

  function placePanel() {
    const r = target.getBoundingClientRect();
    const w = Math.min(380, innerWidth - 16);
    const left = Math.max(8, Math.min(r.right - w, innerWidth - w - 8));
    panel.style.left = left + "px";
    panel.style.maxHeight = "";
    const spaceAbove = r.top - 8, spaceBelow = innerHeight - r.bottom - 8;
    if (spaceAbove >= spaceBelow) {
      panel.style.top = ""; panel.style.bottom = (innerHeight - r.top + 6) + "px";
      panel.style.maxHeight = Math.max(160, spaceAbove - 6) + "px";
    } else {
      panel.style.bottom = ""; panel.style.top = (r.bottom + 6) + "px";
      panel.style.maxHeight = Math.max(160, spaceBelow - 6) + "px";
    }
  }

  function closePanel() {
    if (panel) panel.style.display = "none";
    activeIdx = -1; items = [];
    positionButton();
  }

  let items = [], activeIdx = -1, requestId = 0;

  function render(state) {
    const body = shadow.querySelector(".body"), row = shadow.querySelector(".row");
    body.innerHTML = ""; row.innerHTML = "";
    if (state.loading) {
      body.innerHTML = `<div class="muted"><span class="spin"></span>Đang viết lại cho lịch sự hơn…</div>`;
      return;
    }
    if (state.error === "NO_KEY") {
      body.innerHTML = `<div class="err">Chưa có Claude API key. Mở Cài đặt để thêm key.</div>`;
      row.appendChild(smallBtn("Mở cài đặt", () => chrome.runtime.sendMessage({ type: "polite:openOptions" })));
      return;
    }
    if (state.error) {
      const d = document.createElement("div"); d.className = "err"; d.textContent = state.error; body.appendChild(d);
      row.appendChild(smallBtn("Thử lại", () => trigger(true)));
      return;
    }
    items = state.suggestions;
    items.forEach((s, i) => {
      const b = document.createElement("button");
      b.className = "item";
      const lab = document.createElement("span"); lab.className = "label"; lab.textContent = s.label || `Gợi ý ${i + 1}`;
      const k = document.createElement("span"); k.className = "kbd"; k.textContent = i < 9 ? `${i + 1}` : "";
      lab.appendChild(k);
      b.appendChild(lab);
      b.appendChild(document.createTextNode(s.text));
      b.title = "Bấm để thay vào ô chat";
      b.addEventListener("click", () => choose(i));
      body.appendChild(b);
    });
    row.appendChild(smallBtn("↻ Gợi ý khác", () => trigger(true)));
    row.appendChild(smallBtn("Giữ nguyên", closePanel));
    const hint = document.createElement("span"); hint.className = "kbd"; hint.style.alignSelf = "center";
    hint.textContent = "Phím 1–" + Math.min(items.length, 9) + " để chọn · Esc để đóng"; row.appendChild(hint);
  }

  function smallBtn(label, fn) {
    const b = document.createElement("button"); b.className = "small"; b.textContent = label;
    b.addEventListener("click", fn); return b;
  }

  function choose(i) {
    const s = items[i]; if (!s || !target) return;
    replaceText(target, saved, s.text);
    closePanel();
  }

  function trigger(again) {
    const el = again && target ? target : editableRoot(deepActive()) || target;
    if (!el) return;
    target = el;
    if (!again || !saved) saved = captureSelection(el);
    const text = (saved.text || "").trim();
    ensureUI();
    btn.style.display = "none";
    panel.style.display = "block";
    placePanel();
    if (!text) { render({ error: "Ô chat đang trống. Hãy viết gì đó trước nhé." }); return; }
    render({ loading: true });
    const id = ++requestId;
    const context = location.hostname;
    try {
      chrome.runtime.sendMessage({ type: "polite:suggest", text: saved.text, context }, (res) => {
        if (id !== requestId || !panelOpen()) return;
        if (chrome.runtime.lastError) { render({ error: "Extension vừa được cập nhật, hãy tải lại trang." }); return; }
        render(res || { error: "Không có phản hồi." });
        placePanel();
      });
    } catch (_) {
      render({ error: "Extension vừa được cập nhật, hãy tải lại trang." });
    }
  }

  // ---------- events ----------
  document.addEventListener("focusin", (e) => {
    const el = editableRoot(e.composedPath ? e.composedPath()[0] : e.target);
    if (el) { target = el; ensureUI(); positionButton(); }
  }, true);
  document.addEventListener("input", () => { if (target) positionButton(); }, true);
  document.addEventListener("focusout", () => {
    setTimeout(() => {
      if (panelOpen()) return;
      const a = editableRoot(deepActive());
      if (!a) { if (btn) btn.style.display = "none"; }
    }, 150);
  }, true);
  addEventListener("scroll", () => { positionButton(); if (panelOpen()) placePanel(); }, true);
  addEventListener("resize", () => { positionButton(); if (panelOpen()) placePanel(); });

  document.addEventListener("keydown", (e) => {
    if (!panelOpen()) return;
    if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); closePanel(); return; }
    if (items.length && /^[1-9]$/.test(e.key) && !e.ctrlKey && !e.metaKey && !e.altKey && Number(e.key) <= items.length) {
      e.preventDefault(); e.stopPropagation(); choose(Number(e.key) - 1);
    }
  }, true);

  document.addEventListener("mousedown", (e) => {
    if (panelOpen() && !e.composedPath().includes(host)) closePanel();
  }, true);

  chrome.runtime.onMessage.addListener((msg) => {
    if (msg?.type !== "polite:trigger") return;
    // Only the frame that actually holds the focused editor reacts.
    if (document.hasFocus() && editableRoot(deepActive())) trigger();
  });
})();
