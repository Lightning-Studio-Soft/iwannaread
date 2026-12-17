# Local AI

Local AI runs an AI model on your own PC: private, free, no key. iwannaread starts and
stops the model server itself, so there is no terminal and no service to install.

Pick **Local AI** in Settings (or the setup), then choose **How it runs**.

![Settings, Local AI, with Gemma 4 12B in use and "Recommended for this PC": the models that fit this graphics card, each with its size and a Get button or "In use"](../media/local-ai.png)

## Run by iwannaread (the easy way)

1. Under **Model**, look at **Recommended for this PC**. It lists the models that fit your
   graphics card's free memory, best first:

   | Model | Download | For a graphics card with |
   |---|---|---|
   | Hy-MT3 1.8B (small and fast) | 1.3 GB | about 6 GB, or no card |
   | Gemma 4 E4B (good) | 5.2 GB | 8 GB |
   | Gemma 4 12B (very good) | 7.0 GB | 12 or 16 GB |
   | Gemma 4 26B (best) | 14.4 GB | 20 GB or more |

   All four are Apache-2.0 licensed. If your desktop is using some of the card's memory,
   you may be offered the next smaller one.
2. Press **Get** on one. iwannaread says how much it will download, downloads it from
   Hugging Face (with a progress bar and Cancel), checks the file's SHA-256, and starts
   it. It needs free disk space for the file and about 2 GB more.
3. **What you'll see:** the row reads **In use**, and translations come from the model.
4. Optional: **Check the speed**. iwannaread translates six sample lines and shows how long
   a line takes; it says so when lines are slow (a line median over 1.5 seconds).

How good and how fast, measured on the project's test machine (a shared computer with an
integrated graphics chip, so a real graphics card is usually faster): Gemma 4 12B scored
chrF2 66.0 on 300 lines against reference translations, with a median of 1.2 s a line;
Gemma 4 26B 66.7 at 0.57 s; Gemma 4 E4B 62.2 at 0.53 s; Hy-MT3 1.8B 51.1 at 0.36 s. The
references were written by an AI and no person has reviewed them, so read the numbers as a
comparison between models, not as a grade. The full table and method:
[local-models-2026-12.md](../phase2/local-models-2026-12.md).

## With no graphics card

Local AI offers only the small model (Hy-MT3 1.8B) and runs it on the processor. On four
cores of a fast desktop processor a line took under a second (median 0.82 s); a laptop
will be slower, and the small model mistranslates idioms and names more often. If lines
are too slow for you, use Built in or [Online AI](online-ai.md). A virtual machine's
software graphics do not count as a graphics card.

## Models you already have

Models on this PC are found automatically (the app's own models folder, the Hugging Face
cache and LM Studio) and listed by name and size. To use another file, choose **Choose a
model file…** (a file chooser opens; the files are `.gguf`).

## Ollama

If you already run [Ollama](https://ollama.com), choose **Ollama**. iwannaread finds it,
lists the models you have installed, and uses the one you pick (or type a name from
`ollama list`).

## A server I run

If you run your own llama.cpp server, or any server that speaks the OpenAI-compatible API,
choose **A server I run** and give its address. iwannaread looks at the usual ports by
itself (**Look again** searches again) and starts no server of its own. If you used the old
"Local model" engine, your setting still works and means this.

## Getting a model from Hugging Face

Under Run by iwannaread, **Get a model from Hugging Face** searches
[Hugging Face](https://huggingface.co) for models in the GGUF format, most downloaded
first. Open one to see its files with plain sizes and whether each **fits this PC**, press
**Get**, and iwannaread downloads the file, checks it against Hugging Face's own hash, picks
it and starts it. Downloaded models are listed with **Remove the model**, which deletes
the files.

You do not need to sign in for most models. Signing in lets you download models that ask
you to accept terms first, and raises the download limit. Two ways:

- **Sign in with Hugging Face** opens your browser at Hugging Face, which asks whether to
  let iwannaread read the gated models you have access to. Say yes and the browser hands
  you back to the app. If no browser opens, **Sign in with a code** shows a short code to
  type at huggingface.co instead.
- Or paste an access token from huggingface.co/settings/tokens; iwannaread checks it and
  names your account.

Either way the sign-in is kept in your keyring, never in a file. **Sign out** deletes it.

## If it goes wrong

- **If the model server stops,** iwannaread restarts it once; if it fails again, the
  built-in translator takes over under a notice in the overlay, and **Try again** appears
  where trying again can help.
- **Lines are slow:** press **Check the speed**; pick a smaller model, or use Built in or
  Online AI.
- **It says there is no graphics card:** [Troubleshooting](troubleshooting.md#local-ai-says-there-is-no-graphics-card-or-lines-are-slow).
- **Free the disk:** **Remove the model** in Settings deletes a model downloaded from
  Hugging Face. The files are in `~/.local/share/iwannaread/models`.
- What leaves your PC with Local AI: [Privacy](privacy.md#local-ai).
