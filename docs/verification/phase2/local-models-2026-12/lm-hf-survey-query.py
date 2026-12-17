import json, urllib.request, urllib.parse, sys, time
SINCE = "2026-10-18"
def get(url):
    for i in range(3):
        try:
            return json.load(urllib.request.urlopen(urllib.request.Request(url, headers={"User-Agent":"model-survey"}), timeout=60))
        except Exception as e:
            time.sleep(2)
    return []
seen = {}
def add(params, label):
    q = urllib.parse.urlencode(params)
    for m in get("https://huggingface.co/api/models?" + q + "&full=false"):
        if m.get("createdAt","") < SINCE: continue
        r = seen.setdefault(m["id"], {"id": m["id"], "created": m["createdAt"], "dl": m.get("downloads",0), "likes": m.get("likes",0), "tags": m.get("tags",[]), "hits": set()})
        r["hits"].add(label)
terms = ["translat","ja-en","japanese","vntl","sugoi","shisa","visual novel","hy-mt","mt2","jpn","nihongo","vn-","manga","anime","light novel","jp-en","japanese-english","llm-jp","plamo","sarashina","qwen4","gemma-4","gemma4","lfm3","lfm2","granite","ministral","phi-5","olmo","smollm","seed-x","madlad","nllb","tower","aya","command","glm","kimi"]
for t in terms:
    add({"search":t,"sort":"downloads","direction":-1,"limit":100,"filter":"gguf"}, "s:"+t)
    add({"search":t,"sort":"createdAt","direction":-1,"limit":100}, "c:"+t)
for a in ["google","Qwen","tencent","LiquidAI","mistralai","microsoft","openai","meta-llama","ibm-granite","zai-org","allenai","nvidia","HuggingFaceTB","LGAI-EXAONE","deepseek-ai","moonshotai","ByteDance-Seed","CohereLabs","sbintuitions","pfnet","SakanaAI","cyberagent","rinna","stockmark","tokyotech-llm","shisa-ai","lmg-anon","sugoitoolkit","unsloth","bartowski","ggml-org","lmstudio-community","mradermacher","XiaomiMiMo","inclusionAI","baidu","stepfun-ai","internlm","01-ai","utter-project","Unbabel","facebook","mlx-community","NousResearch","arcee-ai","swiss-ai"]:
    add({"author":a,"sort":"createdAt","direction":-1,"limit":100}, "a:"+a)
json.dump([dict(v,hits=sorted(v["hits"])) for v in seen.values()], open("hf_raw.json","w"))
print(len(seen))
