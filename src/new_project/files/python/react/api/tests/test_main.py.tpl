from fastapi.testclient import TestClient

from main import app

client = TestClient(app)


def test_greets_by_name() -> None:
    response = client.get("/api/greetings/Ada")
    assert response.status_code == 200
    assert response.json() == {"text": "Hello, Ada!"}
