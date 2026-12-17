# Online AI

A large language model through your own API key. The translations are good because the
model sees the recent lines, the [glossary](glossaries.md) and a running summary of the
scene. You pay the provider for what you use; iwannaread itself is free.

## Set it up

1. Make an account with **Anthropic** (keys start `sk-ant-`) or **OpenRouter** (keys
   start `sk-or-`) and create an API key there.
2. In Settings, choose **Online AI**, paste the key, and press **Save** (or Enter). The key
   goes to your system keyring (Secret Service: KWallet, GNOME Keyring and the like),
   never into a file. You can also set `ANTHROPIC_API_KEY` or `OPENROUTER_API_KEY` in the
   environment.
3. Pick a model, or leave the default (Claude Haiku 5.5). Settings suggests some; you can
   type any id.

**What you'll see:** translations as before, now written by the model.

## Good to know

- A line the model fails to answer, or answers too late, is translated by the built-in
  engine instead.
- What is sent, and to whom: [Privacy](privacy.md#online-ai-anthropic-or-openrouter). The
  request is text only, never a picture of your screen.
- Your key is kept in the keyring under the service name `iwannaread`. To remove it, use
  the keyring's own tool (KWalletManager, Seahorse).

## If it goes wrong

- No answer, or a key error: check the key has credit with the provider, and paste it again.
- Lines come in the built-in engine's wording: the model failed or was too slow for that
  line; the overlay says so.
- Nothing may leave your PC: use [Local AI](local-ai.md) instead.
