namespace Hz46.Maui.Views;

/// <summary>
/// The selected state of a chip button in a single-choice row (the view modes of the letter and review pages). The
/// ChipButton styles draw it through a trigger on <see cref="IsSelectedProperty"/>; on Android the native view is
/// marked selected as well, so TalkBack says so.
/// </summary>
public static class ChipState
{
    /// <summary>Handler mapper key that pushes the state to the native view.</summary>
    public const string MapperKey = "HzChipSelected";

    public static readonly BindableProperty IsSelectedProperty = BindableProperty.CreateAttached(
        "IsSelected", typeof(bool), typeof(ChipState), false,
        propertyChanged: (bindable, _, _) => (bindable as IElement)?.Handler?.UpdateValue(MapperKey));

    public static bool GetIsSelected(BindableObject view) => (bool)view.GetValue(IsSelectedProperty);

    public static void SetIsSelected(BindableObject view, bool value) => view.SetValue(IsSelectedProperty, value);
}
