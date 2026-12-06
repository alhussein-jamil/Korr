def main():
    text = "ab 12 +"
    out = []
    i = 0
    while i < len(text):
        c = text[i]
        if c == " ":
            i += 1
        elif c.isdigit():
            while i < len(text) and text[i].isdigit():
                i += 1
            out.append("number")
        elif c.islower():
            while i < len(text) and text[i].islower():
                i += 1
            out.append("ident")
        else:
            out.append("other")
            i += 1
    print(" ".join(out))
main()
