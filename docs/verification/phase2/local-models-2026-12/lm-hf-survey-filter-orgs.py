import json
d=json.load(open("hf_raw.json"))
orgs=("google/","Qwen/","tencent/","LiquidAI/","mistralai/","microsoft/","openai/","meta-llama/","ibm-granite/","zai-org/","allenai/","nvidia/","HuggingFaceTB/","LGAI-EXAONE/","deepseek-ai/","moonshotai/","ByteDance-Seed/","CohereLabs/","sbintuitions/","pfnet/","SakanaAI/","cyberagent/","rinna/","stockmark/","tokyotech-llm/","shisa-ai/","lmg-anon/","sugoitoolkit/","XiaomiMiMo/","inclusionAI/","baidu/","stepfun-ai/","internlm/","utter-project/","Unbabel/","facebook/","arcee-ai/","swiss-ai/","NousResearch/")
for r in sorted(d,key=lambda r:r["created"]):
    if r["id"].startswith(orgs) and not any(x in r["id"] for x in ["-FP8","-AWQ","-GPTQ","NVFP4","-bnb","-MLX","-mlx","onnx","-Base-"]) :
        print(r["created"][:10], r["id"], r["dl"])
