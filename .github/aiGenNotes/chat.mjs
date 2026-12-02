const RESERVED_OPTIONS = new Set(["model", "messages", "stream"]);

export function resolveChatCompletionsUrl(baseUrl) {
  const url = new URL(baseUrl);
  if (!new Set(["http:", "https:"]).has(url.protocol)) {
    throw new Error("Chat Completions URL must use HTTP or HTTPS.");
  }

  const pathname = url.pathname.replace(/\/+$/, "");
  if (pathname.endsWith("/chat/completions")) {
    url.pathname = pathname;
    return url.toString();
  }

  url.pathname = `${pathname}${pathname.endsWith("/v1") ? "" : "/v1"}/chat/completions`;
  return url.toString();
}

export function parseChatCompletionOptions(value) {
  if (!value?.trim()) {
    return {};
  }

  let options;
  try {
    options = JSON.parse(value);
  } catch (error) {
    throw new Error("OPENAI_CHAT_COMPLETIONS_OPTIONS must be valid JSON.", {
      cause: error,
    });
  }

  if (!options || typeof options !== "object" || Array.isArray(options)) {
    throw new Error("OPENAI_CHAT_COMPLETIONS_OPTIONS must be a JSON object.");
  }

  const reserved = Object.keys(options).filter((key) =>
    RESERVED_OPTIONS.has(key),
  );
  if (reserved.length > 0) {
    throw new Error(
      `OPENAI_CHAT_COMPLETIONS_OPTIONS cannot override protocol fields: ${reserved.join(", ")}.`,
    );
  }

  return options;
}

export async function createChatCompletion({
  apiKey,
  baseUrl,
  model,
  messages,
  options = {},
  fetchImpl = fetch,
}) {
  const url = resolveChatCompletionsUrl(baseUrl);
  const response = await fetchImpl(url, {
    body: JSON.stringify({ ...options, messages, model }),
    headers: {
      Authorization: `Bearer ${apiKey}`,
      "Content-Type": "application/json",
    },
    method: "POST",
  });
  const payload = await response.json();

  if (!response.ok) {
    throw new Error(
      `Chat Completions request failed (${response.status}): ${payload.error?.message || response.statusText}`,
    );
  }

  const content = payload.choices?.[0]?.message?.content?.trim();
  if (!content) {
    throw new Error("Chat Completions returned empty content.");
  }

  return content;
}
