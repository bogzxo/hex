@page "/"

<PageTitle>{{html}}</PageTitle>

<main>
    <h1>{{html}}</h1>
    <button @onclick="Add">@clicks.Text</button>
</main>

@code {
    private readonly Clicks clicks = new();

    private void Add() => clicks.Add();
}
