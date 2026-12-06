def main():
    parts = "hello world".split()
    width = 5
    line = ""
    out = ""
    for word in parts:
        if not line:
            line = word
        elif len(line) + 1 + len(word) <= width:
            line += " " + word
        else:
            if out:
                out += "\n"
            out += line
            line = word
    if line:
        if out:
            out += "\n"
        out += line
    print(out)
main()
