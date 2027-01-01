export const bgcolors = [
  {
    name: 'white',
    bg: '#ffffff',
    ink: '#000000',
    outline: '#d9d9d9',
    hudbg: 'rgba(0, 0, 0, 0.08)',
    hudink: 'rgba(0, 0, 0, 0.72)',
  },
  {
    name: 'red',
    bg: '#ff2b2b',
    ink: '#000000',
    outline: '#ffffff',
    hudbg: 'rgba(0, 0, 0, 0.14)',
    hudink: 'rgba(0, 0, 0, 0.86)',
  },
  {
    name: 'orange',
    bg: '#ff7a00',
    ink: '#000000',
    outline: '#ffffff',
    hudbg: 'rgba(0, 0, 0, 0.12)',
    hudink: 'rgba(0, 0, 0, 0.86)',
  },
  {
    name: 'yellow',
    bg: '#ffe600',
    ink: '#000000',
    outline: '#ffffff',
    hudbg: 'rgba(0, 0, 0, 0.1)',
    hudink: 'rgba(0, 0, 0, 0.84)',
  },
  {
    name: 'green',
    bg: '#8ace00',
    ink: '#000000',
    outline: '#ffffff',
    hudbg: 'rgba(0, 0, 0, 0.1)',
    hudink: 'rgba(0, 0, 0, 0.86)',
  },
  {
    name: 'blue',
    bg: '#1e6bff',
    ink: '#000000',
    outline: '#ffffff',
    hudbg: 'rgba(255, 255, 255, 0.16)',
    hudink: 'rgba(255, 255, 255, 0.94)',
  },
  {
    name: 'indigo',
    bg: '#3f00ff',
    ink: '#000000',
    outline: '#ffffff',
    hudbg: 'rgba(255, 255, 255, 0.16)',
    hudink: 'rgba(255, 255, 255, 0.94)',
  },
  {
    name: 'purple',
    bg: '#8b2cff',
    ink: '#000000',
    outline: '#ffffff',
    hudbg: 'rgba(255, 255, 255, 0.16)',
    hudink: 'rgba(255, 255, 255, 0.94)',
  },
  {
    name: 'pink',
    bg: '#ff6ec7',
    ink: '#000000',
    outline: '#ffffff',
    hudbg: 'rgba(0, 0, 0, 0.12)',
    hudink: 'rgba(0, 0, 0, 0.86)',
  },
  {
    name: 'cyan',
    bg: '#00e5ff',
    ink: '#000000',
    outline: '#ffffff',
    hudbg: 'rgba(0, 0, 0, 0.1)',
    hudink: 'rgba(0, 0, 0, 0.86)',
  },
  {
    name: 'black',
    bg: '#000000',
    ink: '#ffffff',
    outline: '#2b2b2b',
    hudbg: 'rgba(255, 255, 255, 0.14)',
    hudink: 'rgba(255, 255, 255, 0.88)',
  },
  {
    name: 'gray',
    bg: '#bdbdbd',
    ink: '#000000',
    outline: '#ffffff',
    hudbg: 'rgba(0, 0, 0, 0.1)',
    hudink: 'rgba(0, 0, 0, 0.84)',
  },
];

export const whiteindex = bgcolors.findIndex((c) => c.name === 'white');
export const blackindex = bgcolors.findIndex((c) => c.name === 'black');
export const musicnote = '♫';
export const idlemodes = ['title', 'dots', 'note'];
export const textmodes = ['normal', 'romaji', 'translation'];

export const demoparagraphs = [
  'turn it up until the speakers shake we came here just to lose track of every hour tonight',
  'every single word snaps right onto the screen building line by line until the whole square is full',
  'late night glow running through the room press z to flip the color from white all the way to black',
];
