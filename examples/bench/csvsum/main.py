def main():
    t = "alice,3\nbob,4\n"
    n = 0
    for row in t.splitlines():
        cols = row.split(",")
        if len(cols) > 1 and cols[1]:
            n += int(cols[1])
    print(n)
main()
