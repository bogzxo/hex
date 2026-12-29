<!doctype html>
<html lang="en">
  <head>
    <meta charset="utf-8">
    <title>{{html}}</title>
  </head>
  <body>
    <h1>{{html}}</h1>
    <form method="post">
      {% csrf_token %}
      <input name="name" placeholder="Name">
      <button>Greet</button>
    </form>
    <ul>
      {% for guest in guests %}
        <li>Hello, {{ guest.name }}!</li>
      {% endfor %}
    </ul>
  </body>
</html>
