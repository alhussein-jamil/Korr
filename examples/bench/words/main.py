def main():
    counts = {}
    for w in "a b a".split():
        counts[w] = counts.get(w, 0) + 1
    for k in sorted(counts):
        print(k, counts[k])
main()
