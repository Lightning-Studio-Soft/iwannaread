# llama-server for "Run by iwannaread" (crates/local-ai): nixpkgs' llama-cpp
# with the Vulkan backend, moved to the release in packaging/llama-cpp.toml
# (nixpkgs has v0.6.0, two months older; `scripts/packaging/llama-pin.sh check`
# keeps the packages together). The build is offline: the web chat UI is left
# out, so no npm dependencies are fetched.
{
  lib,
  llama-cpp-vulkan,
  fetchFromGitHub,
}:
let
  pin = lib.importTOML ../llama-cpp.toml;
  notNpm = p: !(lib.hasInfix "npm" (p.name or "") || lib.hasInfix "nodejs" (p.name or ""));
in
llama-cpp-vulkan.overrideAttrs (old: {
  version = pin.tag;
  src = fetchFromGitHub {
    owner = "ggml-org";
    repo = "llama.cpp";
    rev = pin.commit;
    hash = pin.source_nix_hash;
  };
  # nixpkgs' patch is for v0.6.0's tests.
  patches = [ ];
  nativeBuildInputs = lib.filter notNpm old.nativeBuildInputs;
  npmDeps = null;
  npmDepsHash = null;
  preConfigure = "";
  cmakeFlags = old.cmakeFlags ++ [
    (lib.cmakeBool "LLAMA_BUILD_UI" false)
    (lib.cmakeBool "LLAMA_USE_PREBUILT_UI" false)
    (lib.cmakeFeature "LLAMA_BUILD_NUMBER" pin.number)
    (lib.cmakeFeature "LLAMA_BUILD_COMMIT" (builtins.substring 0 7 pin.commit))
  ];
  # The tests need models and the network.
  doCheck = false;
  postInstall = "";
})
