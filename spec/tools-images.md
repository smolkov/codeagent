# Tools: images

`generate_image` makes images from a text prompt with an image model and
saves them as files (RFC 0047). `/image-gen` does the same for the user,
without the chat model.

## generate_image

The tool is offered only when the user file names an image model with
`[tools] image_model` ([`config.md`](config.md), "Tools"). The image model
is not the chat model: an `openai-compatible` provider (OpenAI's image API
and servers that speak it) or a `gemini` one; `anthropic` makes no images.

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
| `prompt` | yes | What to draw; at most 4000 characters, not empty. |
| `path` | yes | The file to write. With `count` above 1, the first file is `path`, the others get `-2`, `-3` … before the extension (`send.png`, `send-2.png`). |
| `size` | no | `1024x1024` (default), `1536x1024`, `1024x1536`. `gemini` takes it as the aspect ratio `1:1`, `3:2`, `2:3`. |
| `count` | no | 1–4, default 1. |
| `background` | no | `transparent` or `opaque`, where the model supports it. Sent only when given. |
| `overwrite` | no | Allow replacing existing files. Default `false`. |
| `images` | no | 1–4 reference images in the workspace: the call edits or combines them. |
| `mask` | no | A PNG whose transparent areas the first reference image may change; `openai-compatible` only, and only with `images`. |

- **File type.** The extension decides: `.png`, `.jpg` / `.jpeg`, `.webp`;
  a path without one gets `.png`; another extension is an error. `gemini`
  image models make PNG, so a `gemini` call needs a `.png` path.
- **Files.** Each path is checked like `write_file`: resolved, inside the
  workspace or a writable extra directory, by the rules of
  `generate_image`. An existing file is an error unless `overwrite`; a
  directory is always one. Missing parent directories are created. The file
  is written like `write_file` (a temporary file, then a rename). A file
  that appears while the question is open is not replaced, and no image is
  requested.
- **Reference images and mask.** Each is checked with the `read_file` rules
  (a link by where it points), must be a regular file of at most 20 MiB,
  and PNG, JPEG or WebP by its first bytes; a mask must be a PNG. They go
  to the image provider, so the question lists them. A reference that
  `read_file` would ask about makes the call ask.
- **The answer.** Every image is checked before anything is written: PNG,
  JPEG or WebP by its first bytes, a size that can be read, at most 20 MiB.
  An image of another type than the path asks for, or anything that is not
  an image, is an error, and nothing is written. Fewer images than `count`
  are written and said (`openai/image made 1 of 2 images`).
- **Time.** 120 s for the whole call; cancelling the turn cancels the
  request. Only a busy provider (rate limit, overloaded) is tried again: a
  broken connection may have made, and billed, the images already.
- **Errors** of the provider are error results with its message, for
  example a refusal by its content policy; they are not retried.
- **Secrets.** Secret placeholders (RFC 0030) are never filled into the
  prompt: it may go to another provider than the chat.

The result names each file:

```
created assets/icons/send.png (PNG 1024×1024, 1.3 MB) with openai/image
```

`replaced` instead of `created` for an existing file. When the chat model
reads images (`images = true`, and it has not refused them in the session),
the user message with the results also carries the images: a line `The
image generate_image made, to check it:` and each image as in a user
message (RFC 0034), at its original size if it is at most 5 MiB. A larger
image is not sent. A model that does not read images gets the text only.

### Permission and question

- `generate_image` is `ask` by default and in no group: an `edit` rule does
  not allow it, and the scratch directory's built-in rule does not either,
  because the cost, not the file, is the reason to ask. The built-in `deny`
  rule for `.git` covers it ([`config.md`](config.md), "Built-in rules").
- `a` ("always") proposes `generate_image(PATH)`, then
  `generate_image(DIR/**)` and wider, never `edit(…)`.
- The question shows the model, the type and size, the count, the
  background, each file (`new file` or `file` for one replaced), each
  reference image (`sends`) and the mask, and the whole prompt.
- `--yes` answers it, as any `ask`.

### Display

- The entry is `image PATH with MODEL`; done, the result part shows `PNG
  1024×1024, 1.3 MB` (`2 images` for several). The activity line says
  `Drawing PATH`.
- Expanded, and in the details view: the prompt, the model with type and
  size, the files and the reference images. In the details view of a done
  call, `o` opens the first file with the system viewer (`xdg-open`, `open`
  on macOS): only in a local session, as `tui.clipboard = "auto"` decides
  (not over SSH), never with `tui.clipboard = "off"`. The footer then shows
  `o open`. A failure flashes `cannot open: …`.

### Statistics

Each call that made images logs `images_made` with the image model, the
number of images and the tokens it reported ([`sessions.md`](sessions.md),
"Persistence"). It is not a `usage` event: it is no request of the chat
model and does not change the context. `/status` shows a row `images  2
images  openai/image` per image model; `/stats` counts the images and the
tokens for the image model's row (`  3 images` after its numbers).

## /image-gen

`/image-gen PATH PROMPT…` in the TUI makes one image with the session's
image model and writes it to `PATH` in the session's workspace, without the
chat model. The path comes first, so the prompt is the rest of the line.
`/image-gen` without both says `usage: /image-gen PATH PROMPT`.

- It is the request `generate_image` (session, path, prompt) to the server,
  answered with `done` or an error.
- The user asked, so there is no question; the workspace boundary and the
  `deny` rules hold, also the built-in one for `.git`. An existing file is
  an error.
- Size `1024x1024`, one image, no reference images.
- The result is a notice in the session log, not a message to the model.
  An error is shown as an error. What the image model made is counted with
  `images_made`, also when writing failed.
- Without an image model it says `generate_image is not available: no
  [tools] image_model`.
