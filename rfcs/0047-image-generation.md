# Images from text: the `generate_image` tool

- RFC: 0047
- Status: done
- Spec: [`spec/tools-images.md`](../spec/tools-images.md) (new);
  [`spec/tools.md`](../spec/tools.md), the tool table, "Permissions";
  [`spec/config.md`](../spec/config.md), "Files", "Tool defaults", "Tool
  groups", "Built-in rules", "Tools", "Model keys", "Validation";
  [`spec/providers.md`](../spec/providers.md), "Image models";
  [`spec/tui-conversation.md`](../spec/tui-conversation.md), "Details
  view"; [`spec/tui-input.md`](../spec/tui-input.md), the commands;
  [`spec/sessions.md`](../spec/sessions.md), "Persistence";
  [`spec/architecture.md`](../spec/architecture.md), "Protocol";
  [`spec/command.md`](../spec/command.md), "codeagent models";
  [`spec/security.md`](../spec/security.md), "Entry points and guards"

## Summary

A new tool, `generate_image`, lets the model make an image from a text
prompt and save it as a file: an icon, a placeholder picture for a web page,
an illustration for the docs. With reference images it edits or combines
them. The image comes from an image model the user configures, not from the
chat model: OpenAI's image API (and servers that speak it) or a Gemini image
model. Anthropic has no image API. The tool is offered only when an image
model is configured, and asks by default, because each image costs money.
`/image-gen PATH PROMPT` in the TUI makes an image without the chat model.

## Motivation

Front-end and documentation work often needs pictures. Today the model
writes an SVG by hand, leaves a gray box, or tells the user to find an
image. The providers `codeagent` already speaks to can make images; only
the tool and the configuration are missing.

## Scope

In: the tool, image models in the configuration, the two adapters, editing
with reference images and a mask, the permission and its question, saving
the file, the image back to the chat model, the display in the TUI with `o`
to open the file, `/image-gen`, the images in the statistics.

Out:

- Drawing images in the terminal (kitty, sixel); the TUI shows the file and
  can open it.
- Video and audio.
- Saving the old file of an `overwrite` for undo: RFC 0045 is not built.

## Design

The user's answers to the open questions: `kind = "image"` on a model;
editing and `/image-gen` are in; the made image goes back to the model
always, at its original size.

### Configuration

An image model is a model with `kind = "image"` (default `chat`). It needs
no `context_window` and does not read images. It is never a session's model:
`resolve_model` knows only chat models, so `default_model`, `--model`,
`/model`, `commit.model`, `CODEAGENT_MODEL` and the model picker (the
server's `models` answer) leave it out; `codeagent models` lists it with
`image`. On an `anthropic` provider it is a load error.

```toml
[providers.openai.models.image]
id   = "gpt-image-1"
kind = "image"

[tools]
image_model = "openai/image"   # unset: the tool is not offered
```

`image_model` is a user-file key; a project file cannot set `[tools]`, as it
cannot name providers. A chat model or an unknown name there is a load
error.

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
| `path` | yes | File to write. With `count` above 1, the first file is `path`, the others get `-2`, `-3` … before the extension. |
| `size` | no | `1024x1024` (default), `1536x1024`, `1024x1536`; Gemini takes it as an aspect ratio. |
| `count` | no | 1–4, default 1. |
| `background` | no | `transparent` or `opaque`, where the model supports it. |
| `overwrite` | no | As for `write_file`. |
| `images` | no | 1–4 reference images in the workspace: the call edits them. |
| `mask` | no | A PNG, with `images`; `openai-compatible` only. |

- The file type follows the extension: `.png` (default), `.jpg`, `.webp`.
  A path without one gets `.png`. A Gemini image model makes PNG, and
  `codeagent` converts nothing (no image crate), so a Gemini call needs a
  `.png` path; that is checked before the request.
- An existing file is an error, unless `overwrite`. The file is written
  like `write_file` (temporary file, then rename). A file that appears
  while the question is open is not replaced, and nothing is requested.
- Reference images and the mask are checked with the `read_file` rules,
  read as regular files of at most 20 MiB, and must be PNG, JPEG or WebP by
  their first bytes. They go to the image provider, so the question names
  them; one that would ask makes the call ask.
- The bytes from the provider are checked: the first bytes must be the type
  asked for (the check of RFC 0034), the size readable, at most 20 MiB per
  image. Anything else is an error, and nothing is written.
- Timeout 120 s per call; cancelling the turn cancels the request. Only a
  busy provider is retried: a broken connection may have made, and billed,
  the images already.
- Secret placeholders (RFC 0030) are not filled into the prompt: it may go
  to another provider.
- Result: `created assets/icons/send.png (PNG 1024×1024, 1.3 MB) with
  openai/image`. When the chat model reads images (`images = true`), the
  user message with the results also carries a line and the images, at
  their original size when they fit the 5 MiB of a message image; a reduced
  copy would need an image crate. All three APIs take images in the user
  message after the results.

### Adapters

`src/provider/images.rs`, an `ImageProvider` trait apart from the chat
`Provider`:

- **`openai-compatible`:** `POST {base_url}/images/generations` with
  `model`, `prompt`, `n`, `size`, and `background` and `output_format` only
  when not the default. With reference images `POST {base_url}/images/edits`
  as `multipart/form-data`, built by hand (no new crate). The answer is
  `data[].b64_json`; a `url` instead is fetched once, without the key and
  redirects, only over HTTPS or from the provider's host. Usage tokens are
  counted.
- **`gemini`:** `POST {base_url}/v1beta/models/{id}:generateContent` with
  the reference images as `inlineData`, the prompt as text,
  `responseModalities: ["IMAGE"]` and the aspect ratio. One request per
  image. An answer without an image is an error with its reason.
- **`anthropic`:** an image model on it is a load error.
- Errors map as for chat requests; a refusal by the content policy is an
  error result with its message, not a retry.

### Permission and question

- `generate_image` is `ask` by default, checked by `path` like `write_file`;
  it is in no group, so an `edit` rule does not allow it, and the scratch
  directory's built-in rule does not either. The built-in `deny` rule for
  `.git` now covers it.
- `a` proposes `generate_image(PATH)`, then `generate_image(DIR/**)` and
  wider; never `edit(…)`, which would not allow it.
- The question shows the prompt in full, the model, the size, the count,
  the background, the paths, the reference images and the mask.
- `--yes` answers it, as any `ask`.

### Display and statistics

- The entry shows `image PATH with MODEL` and, done, `PNG 1024×1024, 1.3
  MB`; expanded, the prompt and the model. In the details view, `o` opens
  the file with the system viewer (`xdg-open`, `open`), only when the
  session is local, as `tui.clipboard = "auto"` decides.
- An event `images_made` carries the image model, `images: N` and its
  tokens. The draft proposed a `usage` event; that would have reset the
  context gauge and counted a chat request, so it is an event of its own.
  `/status` shows the images per image model; `/stats` counts them, with
  their tokens, for the image model's row. An older log has none.
- The protocol version is `16`: the event, the question details and the
  `generate_image` request are new.

### /image-gen

`/image-gen PATH PROMPT…` (the path first, so the prompt is the rest of the
line; the draft wrote `PROMPT PATH`). The TUI sends the request
`generate_image`; the session runs the tool with the workspace and rules it
started with, in a task of its own. The user typed it, so `ask` is no
question; the boundary and `deny` rules hold. One image of `1024x1024`. The
result is a notice in the log, not a message to the model; `images_made`
counts it, also when writing failed.

### Security checklist

1. Input: the model's prompt and paths (text the model reads), the
   reference images (the repository), the provider's answer (the network).
2. Writes: files in the workspace, checked like `write_file`, also by the
   `.git` rule. It cannot widen later steps: `a` proposes only
   `generate_image` rules.
3. Child processes: `xdg-open` or `open` for `o`, with an absolute path,
   only locally. None for the tool.
4. Terminal: the prompt and paths in the question, shown with hidden
   characters visible like every question; provider errors in results.
5. Limits: 4000 characters of prompt, 4 images, 4 references of 20 MiB,
   20 MiB per answer image, 120 s, only busy retries, `ask` for the cost.
6. A project file cannot set `[tools]`, and may only make the rules of
   `generate_image` stricter. An imported session brings no queued
   messages (RFC 0048), so no image request.

## Spec changes

- `spec/tools-images.md`: new, the tool and `/image-gen`.
- `spec/tools.md`: the table and a row in "Permissions".
- `spec/config.md`: "Files" (`[tools]`), "Tool defaults", "Tool groups",
  "Built-in rules" (`.git`), "Tools" (new), "Model keys" (`kind`),
  "Validation".
- `spec/providers.md`: "Image models".
- `spec/tui-conversation.md`: the short name and `o`;
  `spec/tui-input.md`: `/image-gen`.
- `spec/sessions.md`: the statistics; `spec/architecture.md`: the event,
  the request, protocol `16`.
- `spec/command.md`: `codeagent models` with `kind`.
- `spec/security.md`: a row for images from a provider.
- `readme.md`: configuring an image model, the tool, `/image-gen`.

## Implementation plan

1. **Configuration**
   - Status: done
   - Files: `src/config/`, `src/command/models.rs`, `src/complete.rs`,
     `src/server/requests.rs`
   - Result: `kind`, `image_model`, validation; image models left out of
     the chat model lookups and the picker.
   - Tests: `image_models_and_the_image_model_key`, `image_model_errors`,
     `project_may_not_set_tools`; `image_models_are_listed_with_their_kind`
     (`codeagent models`, also `--json`).
2. **Adapters**
   - Status: done
   - Files: `src/provider/images.rs`, `src/provider/http.rs`,
     `src/provider/remote.rs`
   - Result: one image request per API type, returning checked bytes.
   - Tests: `provider::images::tests` (bodies, answers, multipart, refusals,
     not an image, too large); `provider::tests_http` (base64, URL on the
     provider's host without the key, a URL elsewhere refused, a content
     refusal not retried, a busy provider retried and a broken one not,
     Gemini one request per image, cancel, Anthropic refused).
3. **The tool**
   - Status: done
   - Files: `src/tools/generate_image.rs`, `src/tools/mod.rs`,
     `src/config/permissions.rs`, `src/permissions/session.rs`,
     `src/text/question.rs`
   - Result: the tool is offered, asks, writes files, returns the result.
   - Tests: `tools::tests::images` (not available without an image model,
     the question's details and proposals, `edit` rules do not allow it,
     `.git` and outside denied, argument checks, overwrite, count and
     names, a wrong type writes nothing, a file made while waiting, cancel,
     reference images and the mask with their checks).
4. **The image back to the model**
   - Status: done
   - Files: `src/turn/calls.rs`, `src/turn/ask.rs`, `src/tools/output.rs`
   - Result: a chat model with `images` sees the made image.
   - Tests: `turn::tests::images` (offered only with an image model; the
     image after the result; a model without images gets the text);
     request encoding per API type (`an_image_after_tool_results` in the
     three adapters).
5. **TUI and statistics**
   - Status: done
   - Files: `src/tui/`, `src/text/`, `src/events/mod.rs`,
     `src/protocol/stats.rs`, `src/session/global.rs`
   - Result: the entry, `o`, images in `/status` and `/stats`.
   - Tests: `a_made_image_shows_its_type_and_o_opens_it`,
     `files_open_only_locally`, `generate_image_tool_line_names_the_image`,
     `images_are_counted_for_the_image_model`,
     `an_image_model_row_counts_its_images`.
6. **`/image-gen`**
   - Status: done
   - Files: `src/protocol/mod.rs`, `src/server/requests.rs`,
     `src/session/mod.rs`, `src/tui/app.rs`, `src/tui/commands.rs`
   - Result: the command makes one image without the chat model.
   - Tests: `image_gen_takes_the_path_first_and_the_rest_as_the_prompt`,
     `for_the_user_it_asks_nothing_but_keeps_the_rules`.

## Alternatives

- **Through `run_command` and `curl`:** needs the key in the command's
  environment, which RFC 0035 removes on purpose.
- **An MCP server for images:** `codeagent` has no MCP client yet; this tool
  is small, and can move behind one later.
- **The chat model draws SVG:** works for simple icons and stays possible;
  it does not make photos or illustrations.
- **A reduced copy for the model (512 px):** needs an image crate to decode
  and resize; the original fits the 5 MiB of a message image.

## Open questions

None.
