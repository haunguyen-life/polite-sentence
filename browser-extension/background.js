// PoliteSentence – background service worker: calls the Claude API.
const API_URL = "https://api.anthropic.com/v1/messages";
const DEFAULTS = { apiKey: "", model: "claude-opus-5-5", tone: "friendly-professional", count: 3, showButton: true };

const TONES = {
  "friendly-professional": "friendly and professional, like a considerate colleague",
  "formal": "formal and respectful, suitable for managers, clients or partners",
  "casual-kind": "casual but kind and warm, suitable for close teammates"
};

const SYSTEM_PROMPT = `You rewrite chat messages (Teams, Slack, email, comments) so they are more polite, clear and constructive, while keeping the writer's intent.

Rules:
- Reply in the SAME language as the original message (Vietnamese stays Vietnamese with correct diacritics and suitable pronouns like anh/chị/em/bạn if the original implies them; English stays English; mixed stays mixed).
- Keep the original meaning, facts, requests, names, numbers, links, @mentions, code and emoji intent. Do not invent new information or promises.
- Remove rudeness, blame, sarcasm and harsh commands; soften without becoming vague. Keep it about as short as a chat message should be.
- Each suggestion must be ready to send as-is: no quotes, no explanations, no placeholders.
- Give each suggestion a very short label (2-4 words, in the message's language) describing its style, e.g. "Lịch sự, ngắn gọn".`;

chrome.action.onClicked.addListener(() => chrome.runtime.openOptionsPage());

chrome.commands.onCommand.addListener(async (command) => {
  if (command !== "polish-text") return;
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  if (tab?.id != null) chrome.tabs.sendMessage(tab.id, { type: "polite:trigger" }).catch(() => {});
});

chrome.runtime.onMessage.addListener((msg, _sender, sendResponse) => {
  if (msg?.type === "polite:suggest") {
    suggest(msg.text, msg.context || "").then(sendResponse, (e) => sendResponse({ error: String(e?.message || e) }));
    return true; // async
  }
  if (msg?.type === "polite:openOptions") { chrome.runtime.openOptionsPage(); return false; }
  if (msg?.type === "polite:getSettings") {
    chrome.storage.sync.get(DEFAULTS).then((s) => sendResponse({ showButton: s.showButton }));
    return true;
  }
});

async function suggest(text, context) {
  const s = await chrome.storage.sync.get(DEFAULTS);
  if (!s.apiKey) return { error: "NO_KEY" };
  const count = Math.min(Math.max(Number(s.count) || 3, 1), 5);
  const tone = TONES[s.tone] || TONES["friendly-professional"];

  const userContent =
    `Preferred overall tone: ${tone}.\n` +
    `Write exactly ${count} different suggestions, from the closest to the original wording to the most polished.\n` +
    (context ? `Where this will be posted: ${context}\n` : "") +
    `\nOriginal message:\n<message>\n${text}\n</message>`;

  const body = {
    model: s.model,
    max_tokens: 4000,
    system: SYSTEM_PROMPT,
    output_config: {
      effort: "low",
      format: {
        type: "json_schema",
        schema: {
          type: "object",
          properties: {
            suggestions: {
              type: "array",
              items: {
                type: "object",
                properties: { label: { type: "string" }, text: { type: "string" } },
                required: ["label", "text"],
                additionalProperties: false
              }
            }
          },
          required: ["suggestions"],
          additionalProperties: false
        }
      }
    },
    messages: [{ role: "user", content: userContent }]
  };

  const useFallback = s.model === "claude-opus-5-5" || s.model === "claude-sonnet-5-5";
  let res = await callApi(s.apiKey, useFallback ? { ...body, fallbacks: "default" } : body, useFallback);
  // If the server-side fallback option is rejected for any reason, retry once without it.
  if (useFallback && res.status === 400 && /fallback/i.test(res.errorText || "")) {
    res = await callApi(s.apiKey, body, false);
  }
  if (!res.ok) {
    if (res.status === 401) return { error: "API key không hợp lệ. Mở Cài đặt để kiểm tra lại." };
    if (res.status === 429) return { error: "Đang bị giới hạn tốc độ (429). Thử lại sau vài giây." };
    return { error: `Lỗi API (${res.status}): ${res.errorText?.slice(0, 300) || ""}` };
  }
  const data = res.data;
  if (data.stop_reason === "refusal") return { error: "Claude từ chối viết lại đoạn này." };
  const textBlock = (data.content || []).find((b) => b.type === "text");
  if (!textBlock) return { error: "Không nhận được gợi ý nào." };
  let parsed;
  try { parsed = JSON.parse(textBlock.text); } catch { return { error: "Phản hồi không đúng định dạng, thử lại nhé." }; }
  const suggestions = (parsed.suggestions || []).filter((x) => x && typeof x.text === "string" && x.text.trim());
  if (!suggestions.length) return { error: "Không nhận được gợi ý nào." };
  return { suggestions };
}

async function callApi(apiKey, body, withFallbackBeta) {
  const headers = {
    "content-type": "application/json",
    "x-api-key": apiKey,
    "anthropic-version": "2026-10-21",
    "anthropic-dangerous-direct-browser-access": "true"
  };
  if (withFallbackBeta) headers["anthropic-beta"] = "server-side-fallback-2026-07-01";
  let r;
  try {
    r = await fetch(API_URL, { method: "POST", headers, body: JSON.stringify(body) });
  } catch (e) {
    return { ok: false, status: 0, errorText: "Không kết nối được tới api.anthropic.com: " + e.message };
  }
  if (!r.ok) return { ok: false, status: r.status, errorText: await r.text() };
  return { ok: true, status: r.status, data: await r.json() };
}
