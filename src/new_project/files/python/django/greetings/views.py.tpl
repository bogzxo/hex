from django.http import HttpRequest, HttpResponse
from django.shortcuts import redirect, render

from .models import Guest


def index(request: HttpRequest) -> HttpResponse:
    if request.method == "POST":
        name = request.POST.get("name", "").strip()[:80]
        if name:
            Guest.objects.create(name=name)
        return redirect("index")
    return render(request, "greetings/index.html", {"guests": Guest.objects.order_by("-id")[:20]})
