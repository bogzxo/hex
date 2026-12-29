from fastapi import FastAPI

app = FastAPI(title="{{ident}}")


@app.get("/")
def index() -> dict[str, str]:
    return {"text": "Hello, world!"}


@app.get("/greetings/{name}")
def greeting(name: str) -> dict[str, str]:
    return {"text": f"Hello, {name}!"}
