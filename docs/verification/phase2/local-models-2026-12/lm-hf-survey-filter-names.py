import json,re
d=json.load(open("hf_raw.json"))
pat=re.compile(r'translat|vntl|sugoi|shisa|ja-?en|japan|jpn|\bjp\b|visual.?novel|\bvn\b|manga|anime|light.?novel|nihon|mt2|mt3|hy-mt|simul',re.I)
bad=re.compile(r'W4A|AWQ|GPTQ|FP8|NVFP4|mlx|onnx|exl|-bnb|safetensors-only',re.I)
for r in sorted(d,key=lambda r:r["created"]):
    if pat.search(r["id"]) and not bad.search(r["id"]):
        t=[x for x in r["tags"] if x.startswith(("license:","base_model:","gguf"))]
        print(r["created"][:10], r["id"], r["dl"], " ".join(t)[:110])
