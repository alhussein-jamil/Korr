def main():
    parts = "get --n 4".split()
    found = ""
    for i, part in enumerate(parts):
        if part == "--n" and i + 1 < len(parts):
            found = parts[i + 1]
            break
    print(found)
main()
