from flask import Flask, render_template, request

app = Flask(__name__)


@app.get("/")
def index() -> str:
    return render_template("index.html", name=request.args.get("name", "world"))


@app.get("/greetings/<name>")
def greeting(name: str) -> dict[str, str]:
    return {"text": f"Hello, {name}!"}
