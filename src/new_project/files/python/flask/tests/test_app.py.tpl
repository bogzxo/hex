from app import app


def test_greets_by_name() -> None:
    response = app.test_client().get("/greetings/Ada")
    assert response.json == {"text": "Hello, Ada!"}


def test_page_shows_the_name() -> None:
    assert "Hello, Ada!" in app.test_client().get("/?name=Ada").text
