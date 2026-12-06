def insert(vals, left, right, node, val):
    if node < 0:
        vals.append(val); left.append(-1); right.append(-1)
        return len(vals) - 1
    if val < vals[node]:
        left[node] = insert(vals, left, right, left[node], val)
    else:
        right[node] = insert(vals, left, right, right[node], val)
    return node
def walk(vals, left, right, node):
    if node < 0:
        return ""
    a = walk(vals, left, right, left[node])
    b = walk(vals, left, right, right[node])
    out = a
    if out:
        out += " "
    out += str(vals[node])
    if b:
        out += " " + b
    return out
def main():
    vals, left, right = [], [], []
    root = insert(vals, left, right, -1, 2)
    insert(vals, left, right, root, 1)
    insert(vals, left, right, root, 3)
    print(walk(vals, left, right, root))
main()
