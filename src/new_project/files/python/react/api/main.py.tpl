from fastapi import FastAPI

app = FastAPI(title="{{ident}}")


@app.get("/api/greetings/{name}")
def greeting(name: str) -> dict[str, str]:
    return {"text": f"Hello, {name}!"}
