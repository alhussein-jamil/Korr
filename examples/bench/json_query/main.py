import json
def main():
    v = json.loads('{"n":[4,6]}')
    print(v["n"][0] + v["n"][1])
main()
