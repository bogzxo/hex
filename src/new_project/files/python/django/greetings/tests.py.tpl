from django.test import TestCase


class IndexTest(TestCase):
    def test_greets_by_name(self) -> None:
        response = self.client.post("/", {"name": "Ada"}, follow=True)
        self.assertContains(response, "Hello, Ada!")
