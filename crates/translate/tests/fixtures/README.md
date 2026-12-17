# Test fixtures for iwr-translate

Copied from the S3 spike (`spikes/ttft/tests/fixtures/`), plus one OpenRouter recording made for this crate.

| File | Provenance |
|---|---|
| `openai-llama-server.sse` | **Recorded** 2026-10-08 from llama.cpp `llama-server` build 11429 (d812350, nixpkgs `llama-cpp-vulkan` 0.6.0) serving Sugoi-14B-Ultra Q4_K_M, with `curl -N --data @openai-llama-server.request.json http://127.0.0.1:18473/v1/chat/completions`. Response headers in `openai-llama-server.headers.txt`. |
| `openrouter-recorded.sse` | **Recorded** 2026-10-08 22:24 EDT from OpenRouter (`anthropic/claude-haiku-5.5`, provider pinned to Anthropic, reasoning effort low) by `crates/translate/scripts/record-openrouter-fixture.sh`, with the request in `openrouter-recorded.request.json` and the response status, content type and generation id in `openrouter-recorded.headers.txt`. Haiku echoed the speaker (`Mio: "…"`) even though the system message told it not to, which is the S3 failure the cleaner fixes. |
| `anthropic-docs-basic.sse` | **Transcribed** verbatim from the "Basic streaming request" response in Anthropic's streaming docs (platform.claude.com/docs/en/build-with-claude/streaming, fetched 2026-10-08). Not a live recording: no `ANTHROPIC_API_KEY` was available. |
| `anthropic-docs-thinking.sse` | **Transcribed** verbatim from the "Streaming request with thinking" response in the same page. |
| `anthropic-docs-error.sse` | `message_start` from the basic example plus the documented mid-stream `overloaded_error` event, verbatim. |
| `anthropic-constructed-cache-omitted-thinking.sse` | **Constructed** from documented shapes: `message_start.usage` with the prompt-caching fields (prompt-caching docs), and a thinking block with `display: "omitted"` behaviour (an empty `thinking_delta`, then one `signature_delta`, streaming docs), followed by text. The values are invented. Replace it with a recording once a key is available. |
| `deepl-constructed-response.json` | **Constructed** from the documented `/v2/translate` response fields (`translations[].text`, `detected_source_language`, `model_type_used`; developers.deepl.com/api-reference/translate, fetched 2026-10-08). |
