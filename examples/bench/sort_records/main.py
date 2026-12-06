def main():
    rows = ["b 2", "a 9", "c 1"]
    rows.sort(key=lambda s: int(s.split()[1]))
    for row in rows:
        print(f"row {row}")
main()
