def main():
    t = '{"a":1,"b":20}'
    n = 0
    cur = ""
    for c in t + " ":
        if c.isdigit():
            cur += c
        elif cur:
            n += int(cur)
            cur = ""
    print(n)
main()
