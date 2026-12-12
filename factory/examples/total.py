def total(events):
    return sum(n for kind, n in events)


print(total([("sale", 1200), ("refund", 300)]))
