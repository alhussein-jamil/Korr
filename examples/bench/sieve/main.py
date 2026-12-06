def main():
    limit = 20
    mark = [0] * limit
    p = 2
    while p * p < limit:
        if mark[p] == 0:
            j = p * p
            while j < limit:
                mark[j] = 1
                j += p
        p += 1
    out = []
    for k in range(2, limit):
        if mark[k] == 0:
            out.append(str(k))
    print(" ".join(out))
main()
