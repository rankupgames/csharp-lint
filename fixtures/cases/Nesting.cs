class Nesting
{
    void Ordinary()
    {
        if (a) if (b) if (c) Run();
        if (a) if (b) if (c) if (d) Run();
        if (a) Run(); else if (b) Run(); else if (c) Run(); else Run();
        if (a) { if (b) if (c) Run(); } else Run();
        if (a) { if (b) if (c) if (d) Run(); } else Run();
        if (a) { if (b) { if (c) Run(); } else Run(); }
        if (a) if (b)
        {
            Action lambda = () =>
            {
                if (c) if (d) Run();
                if (c) if (d) if (e) Run();
            };
            Action anonymous = delegate()
            {
                if (c) if (d) Run();
                if (c) if (d) if (e) Run();
            };
            void Local()
            {
                if (c) if (d) Run();
                if (c) if (d) if (e) Run();
            }
        }
        if (a) if (b) { if (c) Run(); } else Run();
        if (a) Run(); else if (b) { if (c) if (d) Run(); }
    }
}
