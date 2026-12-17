# Glossaries

A glossary keeps names and terms translated the same way every time, whichever engine is
working: it turns a name the translator would mangle into the spelling you want.

## Pick one

Choose a glossary in the setup's "Names and terms" step, or in Settings, under Game →
Names and terms. A built-in one comes with iwannaread; Settings lists it by name.

## Make your own

A glossary is a TOML file at `~/.config/iwannaread/glossaries/<id>.toml` (a file with a
built-in glossary's id replaces it). It starts with a name and lists terms:

```toml
name = "My game"

[[term]]
jp = "葵"
en = "Aoi"
note = "the heroine"
```

- `note` is optional.
- Add `also_a_word = true` to a name that is also an ordinary word (such as 零, "zero"): it
  is then replaced only where it stands alone, such as in a name box, and never inside a
  sentence.

**What you'll see:** after you save the file and pick it in Settings, the name comes out as
you wrote it.

The glossary format and how each engine uses it: [glossary.md](../phase2/glossary.md).

## If it goes wrong

- The glossary is not in the list: check the file's folder and that it ends in `.toml`;
  Settings lists a missing one as "(not found)".
- A name is still wrong: check that the `jp` spelling is exactly what the game shows.
