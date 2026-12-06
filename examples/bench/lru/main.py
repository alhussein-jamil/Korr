def main():
    keys, vals = [], []
    def put(key, val):
        if key in keys:
            i = keys.index(key)
            keys.pop(i); vals.pop(i)
        keys.append(key); vals.append(val)
        if len(keys) > 2:
            keys.pop(0); vals.pop(0)
    def get(key):
        if key not in keys:
            return 0
        i = keys.index(key)
        k, v = keys.pop(i), vals.pop(i)
        keys.append(k); vals.append(v)
        return 1
    put("a", 1); put("b", 2)
    hit = get("a")
    put("c", 3)
    miss = get("b")
    print(hit, miss)
main()
