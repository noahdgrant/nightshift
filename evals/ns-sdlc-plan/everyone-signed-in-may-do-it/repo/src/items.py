"""The items of the shopping list, kept in memory."""


class Items:
    def __init__(self):
        self.items = {}
        self.next = 1

    def all(self):
        return list(self.items.values())

    def add(self, name):
        item = {"id": self.next, "name": name, "bought": False}
        self.items[self.next] = item
        self.next += 1
        return item

    def delete(self, number):
        self.items.pop(number, None)
