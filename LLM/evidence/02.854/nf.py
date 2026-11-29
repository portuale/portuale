import json,sys
sys.path.insert(0,'/home/vivo/repo/PORTUALE/pmtest/pytests-contract-suite')
import health_checker as hc
for f in sys.argv[1:]:
    # f = out/<root>.<l>.health ; the plan json is <root>.<l>j.out
    base=f[:-len('.health')]
    root,l=base.rsplit('.',1)
    try: doc=json.load(open(root+'.'+l+'j.out'))
    except Exception as e: print(f,"NOJSON",e); continue
    ref=hc.refusal(doc)
    d=json.load(open(f))
    n=[x for x in d["findings"] if x["failure"] and not x["pre_existing"]]
    print(f.split('/')[-1], "REFUSED("+ref+")" if ref else "", "NEW FAILURES:", 0 if ref else len(n))
    if not ref:
        for x in n: print("  ",x["package"],x["atom"],x["property"],x["reason"])
