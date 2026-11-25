# Images from text: the `generate_image` tool

- RFC: 0047
- Status: draft
- Spec: [`spec/tools.md`](../spec/tools.md), the tool table, "Permissions",
  "write_file"; [`spec/config.md`](../spec/config.md), "Providers and
  models", "Model keys", "Tool defaults"; [`spec/providers.md`](../spec/providers.md),
  "Adapters"; [`spec/tui-conversation.md`](../spec/tui-conversation.md),
  "Images", "Details view"; [`spec/security.md`](../spec/security.md),
  "Entry points and guards"

## Summary

A new tool, `generate_image`, lets the model make an image from a text
prompt and save it as a file: an icon, a placeholder picture for a web page,
an illustration for the docs. The image comes from an image model the user
configures, not from the chat model: OpenAI's image API (and servers that
speak it) or a Gemini image model. Anthropic has no image API. The tool is
offered only when an image model is configured, and asks by default,
because each image costs money.

## Motivation

Front-end and documentation work often needs pictures. Today the model
writes an SVG by hand, leaves a gray box, or tells the user to find an
image. The providers `codeagent` already speaks to can make images; only
the tool and the configuration are missing.

## Scope

In: the tool, image models in the configuration, the two adapters, the
permission and its question, saving the file, the display in the TUI, the
cost in the statistics.

Out:

- Editing an image or giving reference images (`/images/edits`, image parts
  for Gemini); see open question 2.
- Drawing images in the terminal (kitty, sixel); the TUI shows the file and
  can open it.
- Video and audio.
- A TUI command that makes an image without the chat model; see open
  question 3.

## Design

### Configuration

An image model is a model with `kind = "image"` (default `chat`)
**(proposal)**. It needs no `context_window`. It is not offered in the model
picker, `/model` and `default_model`; `codeagent models` lists it with its
kind.

```toml
[providers.openai.models.image]
id   = "gpt-image-1"
kind = "image"

[tools]
image_model = "openai/image"   # unset: the tool is not offered
```

`image_model` is a user-file key; a project file cannot set it, as it
cannot name providers.

### The tool

```json
{
  "prompt": "flat icon of a paper plane, blue on white",
  "path":   "assets/icons/send.png",
  "size":   "1024x1024",
  "count":  1
}
```

| Argument | Required | Meaning |
|----------|----------|---------|
| `prompt` | yes | What to draw; at most 4000 characters. |
| `path` | yes | File to write, in the workspace or the scratch directory. With `count` above 1, `-2`, `-3` … go before the extension. |
| `size` | no | `1024x1024` (default), `1536x1024`, `1024x1536`; the adapter maps it to what the model takes. |
| `count` | no | 1–4, default 1. |
| `background` | no | `transparent` or `opaque` (default), where the model supports it. |

- The file type follows the extension: `.png` (default), `.jpg`, `.webp`. A
  path without one gets `.png`.
- An existing file is an error, unless `overwrite`, as for `write_file`.
  The file is written like `write_file` (temporary file, then rename), and
  RFC 0045 saves the old one if it existed.
- The bytes from the provider are checked: the first bytes must be the type
  asked for (the check of RFC 0034), at most 20 MiB per image. Anything
  else is an error, and nothing is written.
- Timeout 120 s per call **(proposal)**; cancelling the turn cancels the
  request.
- Result: `created assets/icons/send.png (PNG 1024×1024, 1.3 MB) with
  openai/image`. When the chat model reads images (`images = true`), the
  result also carries the image at a reduced size (at most 512 px on the
  long side), so the model can check it and try again **(proposal)**.
  Anthropic takes images inside `tool_result`; for the other two APIs the
  image goes as a part of the same user message, after the results.

### Adapters

- **`openai-compatible`:** `POST {base_url}/images/generations` with
  `model`, `prompt`, `n`, `size`, `background`, `output_format`; the answer
  is `data[].b64_json`. A `url` instead is fetched once, with the same
  redirect and address checks as the provider requests. Usage tokens, when
  sent, are counted.
- **`gemini`:** `POST {base_url}/v1beta/models/{id}:generateContent` with
  `generationConfig.responseModalities: ["IMAGE"]` and the prompt as text;
  the answer's `inlineData` parts are the images. One request per image.
- **`anthropic`:** an image model on it is a load error.
- Errors map as for chat requests (`providers.md`, "Errors"); a refusal by
  the provider's content policy is an error result with its message, not a
  retry.

### Permission and question

- `generate_image` is `ask` by default, checked by `path` like
  `write_file`; it is in no group, so an `edit` rule does not allow it.
  `a` proposes `generate_image(DIR/**)`. A path in the scratch directory
  still asks: the cost, not the file, is the reason.
- The question shows the prompt in full, the model, the size, the count and
  the path.
- `--yes` answers it, as any `ask`.

### Display and statistics

- The entry shows `Image assets/icons/send.png PNG 1024×1024`; expanded,
  the prompt and the model. In the details view, `o` opens the file with
  the system viewer (`xdg-open`, `open`), only when the session is local,
  as `tui.clipboard = "auto"` decides.
- A `usage` event carries the image model and `images: N`. Statistics count
  images per model next to tokens; an older log has none.

## Spec changes

- `spec/tools.md`: the table, a section `generate_image`, a row in
  "Permissions".
- `spec/config.md`, "Model keys": `kind`; a `[tools] image_model` key;
  "Tool defaults": the new tool; "Files": not in a project file.
- `spec/providers.md`, "Adapters": the image requests of `openai-compatible`
  and `gemini`; images in tool results.
- `spec/tui-conversation.md`: the entry and `o` in the details view.
- `spec/sessions.md`, "Statistics": images per model.
- `spec/security.md`: a row for images from a provider.
- `readme.md`: configuring an image model, the tool.

## Implementation plan

1. **Configuration**
   - Status: todo
   - Files: `src/config/`
   - Result: `kind`, `image_model`, validation; image models left out of
     the picker and `default_model`.
   - Tests: config tests: an image model on `anthropic`, `image_model`
     naming a chat model, in a project file, `codeagent models --json`.
2. **Adapters**
   - Status: todo
   - Files: `src/provider/`
   - Result: one image request per API type, returning checked bytes.
   - Tests: recorded answers: base64, URL, an error, a content refusal, bytes
     that are not an image, too large.
3. **The tool**
   - Status: todo
   - Files: `src/tools/generate_image.rs`, `src/tools/mod.rs`,
     `src/permissions/`
   - Result: the tool is offered, asks, writes files, returns the result.
   - Tests: tool tests with a fake image provider: count and names,
     existing file, a path outside the workspace, cancel, the question's
     details.
4. **The image back to the model**
   - Status: todo
   - Files: `src/turn/`, `src/provider/`
   - Result: a chat model with `images` sees a reduced copy.
   - Tests: request encoding per API type; a model without `images` gets
     text only.
5. **TUI and statistics**
   - Status: todo
   - Files: `src/tui/`, `src/session/global.rs`
   - Result: the entry, `o`, images in `/status` and `/stats`.
   - Tests: frame snapshots; statistics from a log with image usage.

## Alternatives

- **Through `run_command` and `curl`:** needs the key in the command's
  environment, which RFC 0035 removes on purpose.
- **An MCP server for images:** `codeagent` has no MCP client yet; this tool
  is small, and can move behind one later.
- **The chat model draws SVG:** works for simple icons and stays possible;
  it does not make photos or illustrations.

## Open questions

1. Is `kind = "image"` on a model the right place, or a separate
   `[images]` table of its own?
2. Should editing an image (reference images, a mask) be in this RFC?
3. Is a TUI command wanted, e.g. `/image-gen PROMPT PATH`, that makes an
   image without asking the chat model?
4. Should the reduced copy go back to the model always, or only when asked
   (`look: true`), to save tokens?
